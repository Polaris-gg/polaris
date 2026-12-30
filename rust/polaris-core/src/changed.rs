//! The files a turn changed as a tree of their folders, as the Electron app lists them
//! (`apps/web/src/lib/turnDiffTree.ts`).

use crate::model::FileChange;
use std::cmp::Ordering;

/// A folder or a file of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// What its row says. Folders that hold nothing but one folder share a row: "src/chat".
    pub name: String,
    /// From the folder the changes were read in, with `/` between the names.
    pub path: String,
    /// Lines; a folder has those of everything in it.
    pub added: usize,
    pub removed: usize,
    /// What a folder holds. A file holds nothing: `None`.
    pub inside: Option<Vec<Node>>,
}

/// A row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub node: &'a Node,
    pub depth: usize,
    /// A folder whose content follows.
    pub open: bool,
}

/// The tree of `files`: folders first, then files, each by name.
pub fn tree(files: &[FileChange]) -> Vec<Node> {
    let split: Vec<(Vec<&str>, &FileChange)> = files.iter().map(|f| (f.path.split(['/', '\\']).filter(|s| !s.is_empty()).collect(), f)).collect();
    level("", split.iter().map(|(names, f)| (names.as_slice(), *f)).collect())
}

/// What is in the folder `at`: each file with the names that are left of its path.
fn level(at: &str, files: Vec<(&[&str], &FileChange)>) -> Vec<Node> {
    let path = |name: &str| if at.is_empty() { name.to_owned() } else { format!("{at}/{name}") };
    let mut folders: Vec<(&str, Vec<(&[&str], &FileChange)>)> = vec![];
    let mut out: Vec<Node> = vec![];
    for (names, f) in files {
        match names {
            [] => {}
            [name] => out.push(Node { name: (*name).to_owned(), path: path(name), added: f.added, removed: f.removed, inside: None }),
            [folder, rest @ ..] => match folders.iter_mut().find(|(name, _)| name == folder) {
                Some((_, inside)) => inside.push((rest, f)),
                None => folders.push((folder, vec![(rest, f)])),
            },
        }
    }
    out.sort_by(|a, b| by_name(&a.name, &b.name));
    folders.sort_by(|a, b| by_name(a.0, b.0));
    let folders = folders.into_iter().map(|(name, files)| {
        let path = path(name);
        let mut inside = level(&path, files);
        // A folder with nothing but one folder in it shares that one's row.
        if let [Node { inside: Some(_), .. }] = inside.as_slice() {
            let only = inside.remove(0);
            return Node { name: format!("{name}/{}", only.name), ..only };
        }
        let sum = |of: fn(&Node) -> usize| inside.iter().map(of).sum();
        Node { name: name.to_owned(), path, added: sum(|n| n.added), removed: sum(|n| n.removed), inside: Some(inside) }
    });
    folders.chain(out).collect()
}

/// The rows to show: what is in a folder only where `open` says so of its path.
pub fn rows<'a>(nodes: &'a [Node], open: &dyn Fn(&str) -> bool) -> Vec<Row<'a>> {
    fn add<'a>(nodes: &'a [Node], depth: usize, open: &dyn Fn(&str) -> bool, out: &mut Vec<Row<'a>>) {
        for node in nodes {
            let open_here = node.inside.is_some() && open(&node.path);
            out.push(Row { node, depth, open: open_here });
            if let Some(inside) = node.inside.as_ref().filter(|_| open_here) {
                add(inside, depth + 1, open, out);
            }
        }
    }
    let mut out = vec![];
    add(nodes, 0, open, &mut out);
    out
}

/// Names as people sort them: capitals do not matter, and "part10" comes after "part9".
fn by_name(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (Some(x), Some(y)) = (a.peek().copied(), b.peek().copied()) else {
            return a.peek().is_some().cmp(&b.peek().is_some());
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
                let mut digits = String::new();
                while let Some(d) = it.next_if(char::is_ascii_digit) {
                    digits.push(d);
                }
                digits.trim_start_matches('0').to_owned()
            };
            let (x, y) = (number(&mut a), number(&mut b));
            x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
        } else {
            a.next();
            b.next();
            x.to_lowercase().cmp(y.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// A number of lines, short (`formatCompactDiffCount`): "999", "1.2k", "12k".
pub fn count(lines: usize) -> String {
    let short = |by: f64, unit: char| {
        let n = lines as f64 / by;
        let n = if n < 10.0 { format!("{n:.1}") } else { format!("{n:.0}") };
        format!("{}{unit}", n.trim_end_matches(".0"))
    };
    match lines {
        0..1_000 => lines.to_string(),
        1_000..1_000_000 => short(1e3, 'k'),
        _ => short(1e6, 'm'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, added: usize, removed: usize) -> FileChange {
        FileChange { path: path.into(), added, removed }
    }

    /// Each row as "depth name +added -removed", with a mark for an open or a closed folder.
    fn drawn(files: &[FileChange], open: &dyn Fn(&str) -> bool) -> Vec<String> {
        let tree = tree(files);
        rows(&tree, open)
            .into_iter()
            .map(|r| {
                let mark = match (&r.node.inside, r.open) {
                    (None, _) => "",
                    (_, true) => "v ",
                    (_, false) => "> ",
                };
                format!("{} {mark}{} +{} -{}", r.depth, r.node.name, r.node.added, r.node.removed)
            })
            .collect()
    }

    #[test]
    fn files_stand_in_their_folders() {
        let files = [file("src/chat/row.rs", 3, 1), file("README.md", 2, 0), file("src/app.rs", 10, 4), file("src/chat/head.rs", 1, 1)];
        assert_eq!(
            drawn(&files, &|_| true),
            ["0 v src +14 -6", "1 v chat +4 -2", "2 head.rs +1 -1", "2 row.rs +3 -1", "1 app.rs +10 -4", "0 README.md +2 -0"],
            "folders before files, with the sums of what they hold"
        );
        assert_eq!(drawn(&files, &|_| false), ["0 > src +14 -6", "0 README.md +2 -0"]);
        assert_eq!(drawn(&files, &|path| path == "src"), ["0 v src +14 -6", "1 > chat +4 -2", "1 app.rs +10 -4", "0 README.md +2 -0"]);
        assert!(drawn(&[], &|_| true).is_empty());
    }

    #[test]
    fn folders_that_only_hold_a_folder_share_a_row() {
        let files = [file("apps/web/src/main.ts", 1, 0), file("apps/web/src/lib/a.ts", 2, 0), file(r"docs\notes\today.md", 5, 5)];
        assert_eq!(drawn(&files, &|_| true), ["0 v apps/web/src +3 -0", "1 v lib +2 -0", "2 a.ts +2 -0", "1 main.ts +1 -0", "0 v docs/notes +5 -5", "1 today.md +5 -5"]);
        let tree = tree(&files);
        assert_eq!((tree[0].path.as_str(), tree[1].path.as_str()), ("apps/web/src", "docs/notes"), "it opens under the whole path");
        assert_eq!(tree[1].inside.as_ref().unwrap()[0].path, "docs/notes/today.md", "always with /");
    }

    #[test]
    fn names_sort_as_people_do() {
        let mut names = ["part10.rs", "Zed.rs", "part9.rs", "alpha.rs", "part09b.rs", "beta.rs", "part"];
        names.sort_by(|a, b| by_name(a, b));
        assert_eq!(names, ["alpha.rs", "beta.rs", "part", "part9.rs", "part09b.rs", "part10.rs", "Zed.rs"]);
    }

    #[test]
    fn many_lines_read_short() {
        assert_eq!([0, 999, 1000, 1234, 9_960, 12_345, 2_500_000].map(count), ["0", "999", "1k", "1.2k", "10k", "12k", "2.5m"]);
    }
}
