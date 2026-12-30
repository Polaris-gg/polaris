//! The combined review of several threads: whose changes are whose. Threads that work in one folder
//! share what is changed in it. Each file goes to the thread that changed it last, as far as the
//! cards of their turns tell.

use crate::diff::FileDiff;
use crate::model::Message;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// The files that a thread changed, and when the turn ended that did so last. 0: that was not kept.
pub type Touched = HashMap<String, u64>;

/// Adds what the turns of a talk changed.
pub fn touch(touched: &mut Touched, messages: &[Message]) {
    let mut close = |end: u64, files: Vec<&str>| {
        for path in files {
            let last = touched.entry(path.to_owned()).or_default();
            *last = end.max(*last);
        }
    };
    let (mut end, mut files) = (0, vec![]);
    for m in messages {
        match m {
            Message::Changes { files: card } => files.extend(card.iter().map(|f| f.path.as_str())),
            Message::Worked { secs, .. } if end > 0 => end += secs,
            m if m.starts_turn() => {
                close(end, std::mem::take(&mut files));
                end = m.began().unwrap_or_default();
            }
            _ => {}
        }
    }
    close(end, files);
}

/// Gives the changed files of a folder to the threads that work in it, by what each has touched;
/// the last of the answer are those that nobody did. Of two that touched a file at the same time
/// the first has it.
pub fn share(files: Vec<FileDiff>, threads: &[&Touched]) -> (Vec<Vec<FileDiff>>, Vec<FileDiff>) {
    let (mut theirs, mut others) = (vec![vec![]; threads.len()], vec![]);
    for file in files {
        let last = |touched: &Touched| [Some(&file.path), file.before.as_ref()].into_iter().flatten().filter_map(|path| touched.get(path)).max().copied();
        let owner = threads.iter().enumerate().filter_map(|(i, touched)| Some((last(touched)?, Reverse(i)))).max();
        match owner {
            Some((_, Reverse(i))) => theirs[i].push(file),
            None => others.push(file),
        }
    }
    (theirs, others)
}

/// What a feature changed.
#[derive(Clone, Debug, Default)]
pub struct Changed<'a> {
    pub project: &'a str,
    /// The folder it did so in, by a number.
    pub folder: usize,
    /// The files that are listed under it.
    pub files: HashSet<&'a str>,
    /// Those that it changed and another one after it, under which they are listed.
    pub before: HashSet<&'a str>,
}

/// What two features have in common, as one of them sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlap<'a> {
    /// The other one.
    pub with: usize,
    /// The files of this one that the other one changed as well, by name.
    pub both: Vec<&'a str>,
    /// Those that are listed under the other one, which changed them later.
    pub later: Vec<&'a str>,
}

/// For each feature, those of its project that changed some of the same files.
pub fn overlaps<'a>(features: &[Changed<'a>]) -> Vec<Vec<Overlap<'a>>> {
    let sorted = |files: &mut dyn Iterator<Item = &'a str>| {
        let mut files: Vec<&str> = files.collect();
        files.sort_unstable();
        files
    };
    let between = |one: &Changed<'a>, with: usize, other: &Changed<'a>| {
        let changed = |path: &&str| other.files.contains(path) || other.before.contains(path);
        // Under the same folder a file is listed once.
        let (both, later) = if one.folder == other.folder {
            (sorted(&mut one.files.iter().copied().filter(changed)), sorted(&mut one.before.intersection(&other.files).copied()))
        } else {
            (sorted(&mut one.files.union(&one.before).copied().filter(changed)), vec![])
        };
        (!both.is_empty() || !later.is_empty()).then_some(Overlap { with, both, later })
    };
    features.iter().enumerate().map(|(i, one)| features.iter().enumerate().filter(|(with, other)| *with != i && one.project == other.project).filter_map(|(with, other)| between(one, with, other)).collect()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Kind;
    use crate::model::FileChange;

    fn prompt(at: Option<u64>, steer: bool) -> Message {
        Message::User { text: "go".into(), attachments: vec![], at, steer }
    }

    fn card(paths: &[&str]) -> Message {
        Message::Changes { files: paths.iter().map(|path| FileChange { path: (*path).into(), added: 1, removed: 0 }).collect() }
    }

    fn touched(files: &[(&str, u64)]) -> Touched {
        files.iter().map(|(path, at)| ((*path).to_owned(), *at)).collect()
    }

    fn paths(files: &[FileDiff]) -> Vec<&str> {
        files.iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn a_thread_touched_what_is_on_its_cards_when_the_turn_ended() {
        let talk = [
            prompt(None, false),
            card(&["old.rs"]),
            Message::Worked { secs: 9, stopped: false },
            prompt(Some(100), false),
            prompt(Some(130), true),
            card(&["a.rs", "b.rs"]),
            Message::Worked { secs: 60, stopped: false },
            prompt(Some(300), false),
            card(&["b.rs"]),
            prompt(Some(400), false),
            card(&[]),
        ];
        let mut all = Touched::new();
        touch(&mut all, &talk);
        assert_eq!(all, touched(&[("old.rs", 0), ("a.rs", 160), ("b.rs", 300)]), "one without a clock counts from its prompt");
        // Another agent of the same thread.
        touch(&mut all, &[prompt(Some(200), false), card(&["a.rs", "b.rs"])]);
        assert_eq!(all, touched(&[("old.rs", 0), ("a.rs", 200), ("b.rs", 300)]));
    }

    #[test]
    fn a_file_goes_to_the_thread_that_changed_it_last() {
        let renamed = FileDiff { before: Some("was.rs".into()), kind: Kind::Renamed, ..FileDiff::new("is.rs".into()) };
        let files = || ["a.rs", "b.rs", "both.rs", "mine.txt"].map(|path| FileDiff::new(path.into())).into_iter().chain([renamed.clone()]).collect::<Vec<_>>();
        let (one, two) = (touched(&[("a.rs", 5), ("both.rs", 5), ("gone.rs", 5)]), touched(&[("b.rs", 5), ("both.rs", 9), ("was.rs", 1)]));
        let (theirs, others) = share(files(), &[&one, &two]);
        assert_eq!(theirs.iter().map(|files| paths(files)).collect::<Vec<_>>(), [vec!["a.rs"], vec!["b.rs", "both.rs", "is.rs"]]);
        assert_eq!(paths(&others), ["mine.txt"]);
        let (theirs, _) = share(files(), &[&touched(&[("a.rs", 0)]), &touched(&[("a.rs", 0)])]);
        assert_eq!([theirs[0].len(), theirs[1].len()], [1, 0]);
        assert_eq!(share(files(), &[]).1.len(), 5);
    }

    #[test]
    fn features_that_changed_the_same_files_know_of_each_other() {
        let feature = |project: &'static str, folder: usize, files: &[&'static str], before: &[&'static str]| Changed { project, folder, files: files.iter().copied().collect(), before: before.iter().copied().collect() };
        let overlap = |with: usize, both: &[&'static str], later: &[&'static str]| Overlap { with, both: both.to_vec(), later: later.to_vec() };
        let features = [
            // Two in one folder: the second one changed two files of the first one after it.
            feature("harbor", 0, &["a.rs"], &["c.rs", "b.rs"]),
            feature("harbor", 0, &["b.rs", "c.rs", "own.rs"], &[]),
            // In a folder of its own.
            feature("harbor", 1, &["a.rs", "b.rs", "new.rs"], &[]),
            feature("harbor", 2, &["alone.rs"], &[]),
            feature("tides", 3, &["a.rs"], &[]),
        ];
        assert_eq!(overlaps(&features), [
            vec![overlap(1, &[], &["b.rs", "c.rs"]), overlap(2, &["a.rs", "b.rs"], &[])],
            vec![overlap(0, &["b.rs", "c.rs"], &[]), overlap(2, &["b.rs"], &[])],
            vec![overlap(0, &["a.rs", "b.rs"], &[]), overlap(1, &["b.rs"], &[])],
            vec![],
            vec![],
        ]);
    }
}
