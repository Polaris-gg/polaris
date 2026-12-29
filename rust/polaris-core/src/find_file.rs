//! Finding a file of a project by its name, as the Electron app's "Go to file"
//! (`ProjectFilePicker.tsx`). A few letters do, as long as they come in their order: "fq" is in
//! "file-queue.ts".

use crate::find_text;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// A file that was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// From the searched folder, with `/` between the names on every system.
    pub path: String,
    /// The bytes of the path that were typed, in their order. None touch.
    pub in_path: Vec<Range<usize>>,
    /// The same in the name at its end.
    pub in_name: Vec<Range<usize>>,
}

impl Found {
    pub fn name(&self) -> &str {
        &self.path[name_at(&self.path)..]
    }
}

/// Where there are more files than this, nobody asks each when it changed.
const DATED: usize = 10_000;

/// The files of a folder that one can be found among, from there on: those whose text is searched
/// ([`find_text::files`]), what changed last first. Where there are very many, by their paths.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let files = find_text::files(dir);
    if files.len() > DATED {
        return files;
    }
    let changed = |file: &PathBuf| std::fs::symlink_metadata(dir.join(file)).ok().filter(|about| !about.is_dir()).map(|about| about.modified().ok());
    let threads = std::thread::available_parallelism().map_or(2, usize::from).clamp(2, 8);
    let part = files.len().div_ceil(threads).max(1);
    let mut dated: Vec<_> = std::thread::scope(|scope| {
        // One that git still knows may be gone.
        let look = |files: &[PathBuf]| files.iter().filter_map(|file| Some((changed(file)?, file.clone()))).collect::<Vec<_>>();
        let parts: Vec<_> = files.chunks(part).map(|files| scope.spawn(move || look(files))).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
    });
    dated.sort_by(|(a, _), (b, _)| b.cmp(a));
    dated.into_iter().map(|(_, file)| file).collect()
}

/// The files that have every typed word, at most `limit`, the best fits first. With nothing typed
/// the first ones as they are.
pub fn find(files: &[PathBuf], query: &str, limit: usize) -> Vec<Found> {
    let words = words(query);
    let path = |file: &PathBuf| {
        let path = file.to_string_lossy();
        if std::path::MAIN_SEPARATOR == '/' { path.into_owned() } else { path.replace(std::path::MAIN_SEPARATOR, "/") }
    };
    let mut fits: Vec<(Fit, usize, String)> = files.iter().enumerate().filter_map(|(at, file)| path_fit(path(file), &words).map(|(fit, path)| (fit, at, path))).collect();
    if !words.is_empty() {
        let key = |(fit, at, path): &(Fit, usize, String)| (*fit, path.len(), *at);
        if fits.len() > limit && limit > 0 {
            fits.select_nth_unstable_by_key(limit - 1, key);
            fits.truncate(limit);
        }
        fits.sort_unstable_by_key(key);
    }
    let marks = |text: &str| together(words.iter().filter_map(|word| place(text, word)).flat_map(|(_, at)| at).collect());
    fits.into_iter()
        .take(limit)
        .map(|(_, _, path)| {
            let (in_path, in_name) = (marks(&path), marks(&path[name_at(&path)..]));
            Found { path, in_path, in_name }
        })
        .collect()
}

/// What is looked for: the typed words, in small letters. A `@` or `./` before them means nothing.
fn words(query: &str) -> Vec<String> {
    query.trim().trim_start_matches(['@', '.', '/']).replace('\\', "/").split_whitespace().map(|word| word.chars().map(small).collect()).collect()
}

/// A letter as a small one. Always one, so that the letters of both texts can be counted alike.
fn small(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

fn name_at(path: &str) -> usize {
    path.rfind('/').map_or(0, |at| at + 1)
}

/// How well something fits: the way it is there, and over how many letters it is spread. The best
/// is the lowest.
type Fit = (u8, usize);

/// The whole of it, or all but its ending.
const WHOLE: u8 = 0;
const STEM: u8 = 1;
const START: u8 = 2;
/// Where a part of the name begins: after a mark, or with a capital.
const PART: u8 = 3;
const INSIDE: u8 = 4;
/// What only the whole path has comes after what the name has.
const OF_PATH: u8 = 5;
/// The letters in their order, with others between them.
const SPREAD: u8 = 10;

fn path_fit(path: String, words: &[String]) -> Option<(Fit, String)> {
    let mut all = (0, 0);
    for word in words {
        let name = place(&path[name_at(&path)..], word).map(|(fit, _)| fit);
        let fit = match name {
            Some(fit) if fit.0 < SPREAD => fit,
            // Letters all over a name may well be one piece of the path.
            name => {
                let whole = place(&path, word).map(|((way, spread), _)| (if way < SPREAD { OF_PATH + way } else { SPREAD + 1 }, spread));
                name.into_iter().chain(whole).min()?
            }
        };
        all = (all.0.max(fit.0), all.1 + fit.1);
    }
    Some((all, path))
}

/// Where a word is in a text, and how well it fits there. In one piece where it is, at the
/// beginning of a part rather than elsewhere; else its letters one after the other.
fn place(text: &str, word: &str) -> Option<(Fit, Vec<Range<usize>>)> {
    let letters: Vec<(usize, char)> = text.char_indices().map(|(at, c)| (at, small(c))).collect();
    let word: Vec<char> = word.chars().collect();
    if word.is_empty() || word.len() > letters.len() {
        return None;
    }
    let end = |k: usize| letters.get(k).map_or(text.len(), |(at, _)| *at);
    let begins = |k: usize| {
        let at = letters[k].0;
        let (before, here) = (text[..at].chars().next_back(), text[at..].chars().next());
        before.is_none_or(|b| !b.is_alphanumeric() || b.is_lowercase() && here.is_some_and(char::is_uppercase))
    };
    let mut piece: Option<usize> = None;
    for k in 0..=letters.len() - word.len() {
        if word.iter().zip(&letters[k..]).all(|(a, (_, b))| a == b) {
            if begins(k) {
                piece = Some(k);
                break;
            }
            piece = piece.or(Some(k));
        }
    }
    if let Some(k) = piece {
        let past = k + word.len();
        let way = match k {
            0 if past == letters.len() => WHOLE,
            0 if letters[past].1 == '.' => STEM,
            0 => START,
            _ if begins(k) => PART,
            _ => INSIDE,
        };
        return Some(((way, 0), vec![end(k)..end(past)]));
    }
    // From the front to where the last letter is, and back to the nearest first one.
    let mut wanted = word.iter();
    let mut next = wanted.next();
    let last = letters.iter().position(|(_, c)| {
        if next == Some(c) {
            next = wanted.next();
        }
        next.is_none()
    })?;
    let mut at = vec![];
    let mut k = last + 1;
    for c in word.iter().rev() {
        k = letters[..k].iter().rposition(|(_, letter)| letter == c)?;
        at.push(end(k)..end(k + 1));
    }
    at.reverse();
    Some(((SPREAD, last - k), together(at)))
}

/// Pieces of a text in their order, with those that touch as one.
fn together(mut pieces: Vec<Range<usize>>) -> Vec<Range<usize>> {
    pieces.sort_by_key(|piece| (piece.start, piece.end));
    let mut out: Vec<Range<usize>> = vec![];
    for piece in pieces {
        match out.last_mut() {
            Some(last) if last.end >= piece.start => last.end = last.end.max(piece.end),
            _ => out.push(piece),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(files: &[&str], query: &str) -> Vec<String> {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        find(&files, query, 50).into_iter().map(|found| found.path).collect()
    }

    /// The path and the name, with what was typed in brackets.
    fn marked(path: &str, query: &str) -> (String, String) {
        let found = find(&[PathBuf::from(path)], query, 1).remove(0);
        let show = |text: &str, at: &[Range<usize>]| {
            let mut out = text.to_owned();
            for piece in at.iter().rev() {
                out.insert(piece.end, ']');
                out.insert(piece.start, '[');
            }
            out
        };
        (show(&found.path, &found.in_path), show(found.name(), &found.in_name))
    }

    #[test]
    fn the_name_itself_comes_first() {
        let files = ["src/queue/index.ts", "src/unqueued.ts", "docs/quiet-under-eaves.md", "src/queue.test.ts", "src/job-queue.ts", "src/queue", "src/queue.ts"];
        assert_eq!(found(&files, "queue"), ["src/queue", "src/queue.ts", "src/queue.test.ts", "src/job-queue.ts", "src/unqueued.ts", "src/queue/index.ts", "docs/quiet-under-eaves.md"]);
        assert_eq!(found(&files, "QUEUE.TS"), ["src/queue.ts", "src/job-queue.ts", "src/unqueued.ts", "src/queue.test.ts", "src/queue/index.ts"], "in any case");
        // Every word, in any order, and a piece of the path.
        assert_eq!(found(&files, "index queue"), ["src/queue/index.ts"]);
        assert_eq!(found(&files, "@src/queue.ts"), ["src/queue.ts", "src/queue.test.ts", "src/unqueued.ts", "src/job-queue.ts", "src/queue/index.ts"]);
        assert_eq!(found(&files, r"queue\index"), ["src/queue/index.ts"]);
        assert!(found(&files, "nowhere").is_empty());
    }

    #[test]
    fn a_few_letters_do() {
        let files = ["src/components/FileBreadcrumbs.tsx", "src/files/breeze.ts", "src/far/below.ts", "fb"];
        assert_eq!(found(&files, "fb"), ["fb", "src/components/FileBreadcrumbs.tsx", "src/far/below.ts", "src/files/breeze.ts"], "those close together first");
        assert_eq!(marked("src/FileBreadcrumbs.tsx", "fcrumbs"), ("src/[F]ileBread[crumbs].tsx".into(), "[F]ileBread[crumbs].tsx".into()));
        // The last place that all letters lead to, not the first one of each.
        assert_eq!(marked("a-snap-shot.rs", "sho").0, "a-snap-[sho]t.rs");
        assert_eq!(marked("s/snack/snpt.rs", "snt").0, "s/snack/[sn]p[t].rs");
    }

    #[test]
    fn what_was_typed_is_marked() {
        assert_eq!(marked("src/queue.ts", "queue"), ("src/[queue].ts".into(), "[queue].ts".into()));
        assert_eq!(marked("src/queue.ts", "src/qu"), ("[src/qu]eue.ts".into(), "queue.ts".into()));
        assert_eq!(marked("src/queue.ts", "ts queue"), ("src/[queue].[ts]".into(), "[queue].[ts]".into()));
        // Letters of more than one byte, also where the small one is longer.
        assert_eq!(marked("docs/Übersicht.md", "übers").1, "[Übers]icht.md");
        assert_eq!(marked("docs/İstanbul-x.md", "x").1, "İstanbul-[x].md");
        assert_eq!(marked("src/queue.ts", " "), ("src/queue.ts".into(), "queue.ts".into()));
    }

    #[test]
    fn only_so_many_are_named() {
        let files: Vec<PathBuf> = (0..500).map(|k| PathBuf::from(format!("src/part-{k:03}.rs"))).collect();
        assert_eq!(find(&files, "", 200).len(), 200);
        let some = find(&files, "part", 3);
        assert_eq!(some.iter().map(|found| found.path.as_str()).collect::<Vec<_>>(), ["src/part-000.rs", "src/part-001.rs", "src/part-002.rs"]);
        assert!(find(&files, "part", 0).is_empty());
    }

    #[test]
    fn what_changed_last_leads() {
        let dir = std::env::temp_dir().join(format!("polaris-find-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let now = std::time::SystemTime::now();
        for (name, ago) in [("a.txt", 300), ("src/b.rs", 10), ("c.txt", 100)] {
            std::fs::write(dir.join(name), "x").unwrap();
            std::fs::File::options().write(true).open(dir.join(name)).unwrap().set_modified(now - std::time::Duration::from_secs(ago)).unwrap();
        }
        let named = |files: Vec<PathBuf>| find(&files, "", 10).into_iter().map(|found| found.path).collect::<Vec<_>>();
        assert_eq!(named(files(&dir)), ["src/b.rs", "c.txt", "a.txt"]);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(files(&std::env::temp_dir().join("polaris-find-file-nowhere")).is_empty());
    }
}
