//! Searching the text of a project's files, as the Electron app's "Search project contents"
//! (`WorkspaceSearchIndex.ts`): the lines in which something is, with the places of every hit.
//!
//! There is no index: each search reads the files, on several threads, and stops at a number of
//! lines. It goes on in stretches, so that what it found can be shown meanwhile.

use crate::{files, git};
use regex::{Regex, RegexBuilder};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How what is typed is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Capitals are not small letters.
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// The lines of a file that something is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// From the searched folder, with `/` between the names on every system.
    pub path: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Counted from 1.
    pub number: usize,
    /// As much of it as is shown.
    pub text: String,
    /// The bytes of `text` that were looked for, in their order. None touch.
    pub hits: Vec<Range<usize>>,
}

/// The most lines that are looked for, and in one file, so that it does not fill the list.
pub const LINES: usize = 500;
const LINES_OF_ONE: usize = 100;
/// Larger files are left out.
const LARGE: u64 = 10 << 20;
/// How many files and folders are gone through where git does not know them.
const BUDGET: usize = 60_000;
/// Git's rule for a file that is no text: a zero in its beginning.
const BEGINNING: usize = 8000;

/// The files of a folder that are searched, from there on: those that git has or would add, or
/// without git all but dependencies and what was built.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut known: Vec<PathBuf> = git::list(dir, &["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "."]).unwrap_or_default().into_iter().map(PathBuf::from).collect();
    if known.is_empty() {
        // Not a repository, or a folder that one around it ignores.
        return files::under(dir, BUDGET);
    }
    known.sort();
    // One that is in conflict is named for each side.
    known.dedup();
    known
}

/// A search on its way through the files of a folder, one stretch of time after the other.
pub struct Search {
    dir: PathBuf,
    files: Arc<Vec<PathBuf>>,
    pattern: Regex,
    word: bool,
    /// The first file that was not searched yet, and how many more lines are wanted.
    next: usize,
    room: usize,
    /// Enough was found, and there may be more.
    pub cut: bool,
    /// What was typed is no regular expression, so it is looked for as it stands.
    pub bad_pattern: bool,
}

impl Search {
    /// `None` if there is nothing to look for.
    pub fn new(dir: PathBuf, files: Arc<Vec<PathBuf>>, query: &str, options: Options) -> Option<Search> {
        let (pattern, bad_pattern) = pattern(query, options).filter(|_| !query.trim().is_empty())?;
        Some(Search { dir, files, pattern, word: options.word, next: 0, room: LINES, cut: false, bad_pattern })
    }

    /// All files were searched, or enough was found.
    pub fn ended(&self) -> bool {
        self.room == 0 || self.next >= self.files.len()
    }

    /// Searches on for so long, or until `stop` is set. What is found comes in the order the files
    /// were given in.
    pub fn go_on(&mut self, long: Duration, stop: &AtomicBool) -> Vec<File> {
        let until = Instant::now() + long;
        let (next, lines) = (AtomicUsize::new(self.next), AtomicUsize::new(0));
        let found: Mutex<Vec<(usize, File)>> = Mutex::default();
        let look = || {
            // One buffer for all files that this thread reads.
            let mut held = Vec::new();
            while lines.load(Relaxed) < self.room && !stop.load(Relaxed) {
                // Taken in turn, so that no file before the last one that has a hit is left out.
                let at = next.fetch_add(1, Relaxed);
                let Some(path) = self.files.get(at) else { return };
                let in_it = text(&self.dir.join(path), &mut held).map(|text| lines_of(&text, &self.pattern, self.word)).unwrap_or_default();
                if !in_it.is_empty() {
                    lines.fetch_add(in_it.len(), Relaxed);
                    let path = path.to_string_lossy();
                    let path = if std::path::MAIN_SEPARATOR == '/' { path.into_owned() } else { path.replace(std::path::MAIN_SEPARATOR, "/") };
                    found.lock().unwrap_or_else(|e| e.into_inner()).push((at, File { path, lines: in_it }));
                }
                // Asked after a file, so that every stretch gets somewhere.
                if Instant::now() >= until {
                    return;
                }
            }
        };
        let threads = std::thread::available_parallelism().map_or(2, usize::from).clamp(2, 8).min(self.files.len().max(1));
        std::thread::scope(|scope| {
            for _ in 1..threads {
                scope.spawn(look);
            }
            look();
        });
        self.next = next.into_inner().min(self.files.len());
        let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
        found.sort_by_key(|(at, _)| *at);
        let mut out = vec![];
        for (_, mut file) in found {
            self.cut |= file.lines.len() > self.room;
            file.lines.truncate(self.room);
            self.room -= file.lines.len();
            if file.lines.is_empty() {
                break;
            }
            out.push(file);
        }
        // All that were asked for, and files are left.
        self.cut |= self.room == 0 && self.next < self.files.len();
        out
    }
}

/// What is looked for, and whether what was typed is none and is taken as it stands.
fn pattern(query: &str, options: Options) -> Option<(Regex, bool)> {
    let build = |pattern: &str| RegexBuilder::new(pattern).case_insensitive(!options.case).multi_line(true).crlf(true).build().ok();
    match options.regex.then(|| build(query)) {
        Some(Some(pattern)) => Some((pattern, false)),
        tried => build(&regex::escape(query)).map(|pattern| (pattern, tried.is_some())),
    }
}

/// The text of a file, if it is a file with text in it. A link is not followed: in an isolated
/// project an agent can point one at a private file, and what is in the project is found there.
fn text<'a>(path: &Path, held: &'a mut Vec<u8>) -> Option<std::borrow::Cow<'a, str>> {
    use std::io::Read;
    let about = std::fs::symlink_metadata(path).ok()?;
    if !about.is_file() || about.len() == 0 || about.len() > LARGE {
        return None;
    }
    held.clear();
    std::fs::File::open(path).ok()?.take(LARGE).read_to_end(held).ok()?;
    if held[..held.len().min(BEGINNING)].contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(held))
}

fn lines_of(text: &str, pattern: &Regex, word: bool) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    // Where the line `number` begins.
    let (mut begin, mut number) = (0, 1);
    let mut from = 0;
    while out.len() < LINES_OF_ONE
        && let Some(hit) = pattern.find_at(text, from)
    {
        // To the line it begins in.
        let before = &text[begin..hit.start()];
        number += before.bytes().filter(|b| *b == b'\n').count();
        begin += before.rfind('\n').map_or(0, |at| at + 1);
        let end = text[hit.start()..].find('\n').map_or(text.len(), |at| hit.start() + at);
        let line = text[begin..end].trim_end_matches('\r');
        // An expression may go on over lines, or be found between two letters: neither is shown.
        let mut hits: Vec<Range<usize>> = vec![];
        for hit in pattern.find_iter(line).map(|hit| hit.range()).filter(|hit| !hit.is_empty() && (!word || is_word(line, hit))) {
            match hits.last_mut() {
                Some(last) if last.end >= hit.start => last.end = last.end.max(hit.end),
                _ => hits.push(hit),
            }
        }
        if !hits.is_empty() {
            let (text, hits) = shown(line, &hits);
            out.push(Line { number, text, hits });
        }
        if end >= text.len() {
            break;
        }
        (begin, from, number) = (end + 1, end + 1, number + 1);
    }
    out
}

/// Whether nothing of a word goes on beside a hit. What is no letter needs no end: "->foo" is in
/// "a->foo".
fn is_word(line: &str, hit: &Range<usize>) -> bool {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let (before, after) = (line[..hit.start].chars().next_back(), line[hit.end..].chars().next());
    let found = &line[hit.clone()];
    !(letter(before) && letter(found.chars().next()) || letter(after) && letter(found.chars().next_back()))
}

/// A hit that begins farther in than this would be cut off: its line is shown from a little before
/// it.
const FAR: usize = 56;
const LEAD: usize = 16;
/// The most of a line that is kept, in bytes.
const KEPT: usize = 400;

/// What is shown of a line, and where the hits are in that. Tabs are blanks.
fn shown(line: &str, hits: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let before = &line[..hits[0].start];
    let from = if before.chars().nth(FAR).is_some() { before.char_indices().rev().nth(LEAD).map_or(0, |(at, _)| at) } else { 0 };
    let mut out = String::from(if from > 0 { "…" } else { "" });
    let mut add = |part: &str| {
        let begin = out.len();
        for c in part.chars() {
            match c {
                _ if out.len() >= KEPT => break,
                '\t' => out.push_str("    "),
                c => out.push(c),
            }
        }
        begin..out.len()
    };
    let (mut at, mut moved) = (from, vec![]);
    for hit in hits {
        add(&line[at..hit.start]);
        moved.push(add(&line[hit.clone()]));
        at = hit.end;
    }
    add(&line[at..]);
    moved.retain(|hit| !hit.is_empty());
    (out, moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("polaris-find-text-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        dir
    }

    fn search(dir: &Path, query: &str, options: Options) -> Search {
        Search::new(dir.to_owned(), Arc::new(files(dir)), query, options).unwrap()
    }

    fn look(dir: &Path, query: &str, options: Options) -> Vec<File> {
        let mut search = search(dir, query, options);
        let found = search.go_on(Duration::from_secs(60), &AtomicBool::new(false));
        assert!(search.ended());
        found
    }

    fn count(found: &[File]) -> usize {
        found.iter().map(|file| file.lines.len()).sum()
    }

    /// The numbers of the lines, and what was found in each.
    fn seen(text: &str, query: &str, options: Options) -> Vec<(usize, Vec<String>)> {
        let (pattern, _) = pattern(query, options).unwrap();
        lines_of(text, &pattern, options.word).into_iter().map(|line| (line.number, line.hits.iter().map(|hit| line.text[hit.clone()].to_owned()).collect())).collect()
    }

    const ANY: Options = Options { case: false, word: false, regex: false };

    #[test]
    fn lines_are_found_with_all_their_hits() {
        let text = "let a = 1;\r\nLet b = a;\n\nfn c() { let d; let e }\nlast let";
        assert_eq!(seen(text, "let", ANY), [(1, vec!["let".into()]), (2, vec!["Let".into()]), (4, vec!["let".into(), "let".into()]), (5, vec!["let".into()])]);
        assert_eq!(seen(text, "Let", Options { case: true, ..ANY }), [(2, vec!["Let".into()])]);
        assert_eq!(seen("Äpfel und äpfel", "äPFEL", ANY), [(1, vec!["Äpfel".into(), "äpfel".into()])], "letters of every script");
        // Plain text is no expression, and touching hits are one.
        assert_eq!(seen("a.b axb", "a.b", ANY), [(1, vec!["a.b".into()])]);
        assert_eq!(seen("aaaa", "aa", ANY), [(1, vec!["aaaa".into()])]);
    }

    #[test]
    fn a_whole_word_ends_where_letters_do() {
        let word = Options { word: true, ..ANY };
        assert_eq!(seen("sum sums _sum sum. (sum)", "sum", word), [(1, vec!["sum".into(), "sum".into(), "sum".into()])]);
        assert_eq!(seen("a->foo a->food", "->foo", word), [(1, vec!["->foo".into()])]);
        assert!(seen("übersum", "sum", word).is_empty());
    }

    #[test]
    fn an_expression_is_looked_for_line_by_line() {
        let regex = Options { regex: true, ..ANY };
        assert_eq!(seen("one\ntwo  three\n", r"^\w+\s+\w+$", regex), [(2, vec!["two  three".into()])], "not over the end of a line");
        assert_eq!(seen("a1\r\nb2\r\n", r"\d$", regex), [(1, vec!["1".into()]), (2, vec!["2".into()])]);
        assert!(seen("abc\nabc", "x*", regex).is_empty(), "nothing is found between letters");
        // One that is none is looked for as it stands, and said so.
        let folder = dir("pattern");
        std::fs::write(folder.join("a.rs"), "call(x)\n").unwrap();
        assert!(search(&folder, "call(", regex).bad_pattern);
        assert_eq!(count(&look(&folder, "call(", regex)), 1);
        assert!(!search(&folder, r"call\(", regex).bad_pattern);
        assert!(Search::new(folder.clone(), Arc::default(), "  ", regex).is_none(), "blanks are nothing to look for");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_line_shows_its_first_hit() {
        let (text, hits) = shown("\tlet\tx = 1;", &[5..6]);
        assert_eq!((text.as_str(), &text[hits[0].clone()]), ("    let    x = 1;", "x"));
        // Far in: from a little before it.
        let long = format!("{}needle{}", "ä".repeat(3000), "z".repeat(3000));
        let at = long.find("needle").unwrap();
        let (text, hits) = shown(&long, &[at..at + 6]);
        assert!(text.starts_with("…ä") && text.len() <= KEPT + 4, "{}", text.len());
        assert_eq!(&text[hits[0].clone()], "needle");
        assert_eq!(text[..hits[0].start].chars().count(), LEAD + 2);
        // What lies behind the end is no hit any more.
        let many: Vec<Range<usize>> = (0..1000).map(|k| k * 2..k * 2 + 1).collect();
        let (text, hits) = shown(&"ab".repeat(1000), &many);
        assert!(hits.len() == KEPT / 2 && hits.iter().all(|hit| &text[hit.clone()] == "a"));
    }

    #[test]
    fn text_is_searched_and_nothing_else() {
        let dir = dir("files");
        std::fs::write(dir.join("src/b.rs"), "needle here\nand Needle\n").unwrap();
        std::fs::write(dir.join("a.txt"), "a needle").unwrap();
        std::fs::write(dir.join("picture.bin"), b"needle\0needle").unwrap();
        std::fs::write(dir.join("latin.txt"), b"caf\xe9 needle").unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("node_modules/x.js"), "needle").unwrap();
        let paths = |found: &[File]| {
            let mut paths: Vec<String> = found.iter().map(|file| file.path.clone()).collect();
            paths.sort();
            paths
        };
        let found = look(&dir, "needle", ANY);
        assert_eq!(paths(&found), ["a.txt", "latin.txt", "src/b.rs"]);
        assert_eq!(count(&found), 4);
        // A link out of the folder leads to nothing.
        #[cfg(unix)]
        {
            let secret = dir.with_extension("secret");
            std::fs::write(&secret, "needle").unwrap();
            std::os::unix::fs::symlink(&secret, dir.join("link.txt")).unwrap();
            assert_eq!(paths(&look(&dir, "needle", ANY)), ["a.txt", "latin.txt", "src/b.rs"]);
            std::fs::remove_file(secret).unwrap();
        }
        // In a repository, what git ignores is left out, and what is new is not.
        let git = |args: &[&str]| assert!(git::own().arg("-C").arg(&dir).args(args).output().unwrap().status.success(), "{args:?}");
        git(&["init", "-q"]);
        std::fs::write(dir.join(".gitignore"), "latin.txt\nnode_modules\n").unwrap();
        assert_eq!(paths(&look(&dir, "needle", ANY)), ["a.txt", "src/b.rs"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_search_ends() {
        let dir = dir("many");
        for k in 0..12 {
            std::fs::write(dir.join(format!("f{k:02}.txt")), "needle\n".repeat(120)).unwrap();
        }
        let mut search = search(&dir, "needle", ANY);
        let found = search.go_on(Duration::from_secs(60), &AtomicBool::new(false));
        assert_eq!((count(&found), found.len(), search.cut, search.ended()), (LINES, 5, true, true), "a hundred of each");
        assert_eq!(found.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["f00.txt", "f01.txt", "f02.txt", "f03.txt", "f04.txt"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_search_goes_on_where_it_was() {
        let dir = dir("stretches");
        for k in 0..60 {
            std::fs::write(dir.join(format!("f{k:02}.txt")), format!("needle {k}\n")).unwrap();
        }
        let mut search = search(&dir, "needle", ANY);
        let stop = AtomicBool::new(false);
        // Without any time at all each thread still searches a file.
        let mut found = search.go_on(Duration::ZERO, &stop);
        assert!(!found.is_empty() && found.len() < 60 && !search.ended() && !search.cut, "{}", found.len());
        while !search.ended() {
            found.extend(search.go_on(Duration::ZERO, &stop));
        }
        assert_eq!(found.iter().map(|file| file.path.clone()).collect::<Vec<_>>(), (0..60).map(|k| format!("f{k:02}.txt")).collect::<Vec<_>>(), "every file once, in order");
        assert!(!search.cut);
        // Something else was asked for meanwhile.
        let mut search = Search { next: 0, room: LINES, ..search };
        stop.store(true, Relaxed);
        assert!(search.go_on(Duration::from_secs(60), &stop).is_empty() && !search.ended());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
