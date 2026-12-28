//! Reads the patches git writes: the files in them, and each line with its place before and after.

/// What became of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    New,
    Deleted,
    Changed,
    Renamed,
}

/// One file of a patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    /// Its path now, or the last one it had.
    pub path: String,
    /// What it was called before, if that was something else.
    pub before: Option<String>,
    pub kind: Kind,
    /// Git shows no lines of it.
    pub binary: bool,
    /// Who may run it changed, for example.
    pub mode: bool,
    pub added: usize,
    pub removed: usize,
    pub hunks: Vec<Hunk>,
    pub part: Part,
}

/// How many of a file's lines are in its hunks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Part {
    #[default]
    All,
    /// None yet: all files together are too long to be read at once.
    None,
    /// The first ones, of a very long file. The counts are of all.
    Some,
}

impl FileDiff {
    pub fn new(path: String) -> FileDiff {
        FileDiff { path, before: None, kind: Kind::Changed, binary: false, mode: false, added: 0, removed: 0, hunks: vec![], part: Part::All }
    }
}

/// Lines that stand together, some of them changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The number of its first line before and after. With no lines on a side: of the line above it.
    pub old: usize,
    pub new: usize,
    /// The function or section it is in, as far as git can tell.
    pub place: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The line stayed.
    Both,
    Old,
    New,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub side: Side,
    /// Its number in the file as it was and as it is; 0 on a side it is not on.
    pub old: usize,
    pub new: usize,
    pub text: Box<str>,
    /// The file ends right after it, without a line break.
    pub last: bool,
}

impl Hunk {
    /// The number of the first line after it, before and after.
    pub fn end(&self) -> (usize, usize) {
        let count = |side| self.lines.iter().filter(|l| l.side == Side::Both || l.side == side).count();
        let after = |start: usize, count: usize| if count == 0 { start + 1 } else { start + count };
        (after(self.old, count(Side::Old)), after(self.new, count(Side::New)))
    }
}

/// A name as git writes it: as it is, or in quotes with the unusual signs written out.
fn unquoted(name: &str) -> String {
    let Some(inside) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else { return name.to_owned() };
    let mut out = vec![];
    let mut bytes = inside.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(d @ b'0'..=b'7') => {
                let mut code = u32::from(d - b'0');
                for _ in 0..2 {
                    let Some(d) = bytes.next_if(|d| (b'0'..=b'7').contains(d)) else { break };
                    code = code * 8 + u32::from(d - b'0');
                }
                out.push(code as u8);
            }
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(b'a') => out.push(7),
            Some(b'b') => out.push(8),
            Some(b'v') => out.push(11),
            Some(b'f') => out.push(12),
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The name in a `---` or `+++` line. `None`: there is no file on that side.
fn named(rest: &str, prefix: &str) -> Option<String> {
    // Git ends a name with spaces in it with a tab.
    let name = unquoted(rest.strip_suffix('\t').unwrap_or(rest));
    if name == "/dev/null" { None } else { Some(name.strip_prefix(prefix).map(str::to_owned).unwrap_or(name)) }
}

/// The name in a `diff --git` line, which says it twice. A file whose name changed says so in lines
/// of its own.
fn twice_named(rest: &str) -> Option<String> {
    if rest.starts_with('"') {
        let end = rest.rfind(" \"b/")?;
        return Some(unquoted(&rest[end + 1..]).strip_prefix("b/")?.to_owned());
    }
    // "a/name b/name"
    let half = rest.len().checked_sub(1)? / 2;
    let name = rest.get(half + 1..)?.strip_prefix("b/")?;
    (rest.get(..half)?.strip_prefix("a/")? == name).then(|| name.to_owned())
}

/// The start of `-12,3` or `+12`, and how many lines it stands for.
fn range(part: &str, sign: char) -> Option<(usize, usize)> {
    let part = part.strip_prefix(sign)?;
    let (start, count) = part.split_once(',').unwrap_or((part, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

/// The files of a patch. One that was cut off ends with what there is of it. What is no patch gives
/// none.
pub fn parse(patch: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = vec![];
    // The lines still to come in the hunk, before and after.
    let mut left = (0, 0);
    // The numbers of the next lines.
    let mut at = (0, 0);
    for line in patch.split_terminator('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(file) = files.last_mut() {
            if left != (0, 0) {
                // An empty line may have lost the space that stands for "stayed".
                let (sign, text) = line.split_at_checked(1).unwrap_or((" ", ""));
                let side = match sign {
                    " " => Side::Both,
                    "-" => Side::Old,
                    "+" => Side::New,
                    _ => {
                        end_line(file, sign);
                        continue;
                    }
                };
                let take = |left: &mut usize, at: &mut usize, on: bool| {
                    if !on {
                        return 0;
                    }
                    *left = left.saturating_sub(1);
                    *at += 1;
                    *at - 1
                };
                let old = take(&mut left.0, &mut at.0, side != Side::New);
                let new = take(&mut left.1, &mut at.1, side != Side::Old);
                match side {
                    Side::Old => file.removed += 1,
                    Side::New => file.added += 1,
                    Side::Both => {}
                }
                if let Some(hunk) = file.hunks.last_mut() {
                    hunk.lines.push(Line { side, old, new, text: text.into(), last: false });
                }
                continue;
            }
            if line.starts_with('\\') {
                end_line(file, "\\");
                continue;
            }
            if let Some(hunk) = line.strip_prefix("@@ ") {
                let mut parts = hunk.splitn(4, ' ');
                let (old, new) = (parts.next().and_then(|p| range(p, '-')), parts.next().and_then(|p| range(p, '+')));
                if let (Some(old), Some(new)) = (old, new) {
                    (left, at) = ((old.1, new.1), (old.0, new.0));
                    file.hunks.push(Hunk { old: old.0, new: new.0, place: parts.nth(1).unwrap_or("").to_owned(), lines: vec![] });
                }
                continue;
            }
            if file.hunks.is_empty() && head_line(file, line) {
                continue;
            }
        }
        if let Some(names) = line.strip_prefix("diff --git ") {
            files.push(FileDiff::new(twice_named(names).unwrap_or_default()));
        }
    }
    // Without a name it was cut off right where it began.
    files.retain(|f| !f.path.is_empty());
    files
}

/// `\ No newline at end of file`: it is about the line above it.
fn end_line(file: &mut FileDiff, sign: &str) {
    if sign == "\\"
        && let Some(line) = file.hunks.last_mut().and_then(|h| h.lines.last_mut())
    {
        line.last = true;
    }
}

/// Takes in what stands between a file's first line and its hunks. Whether the line is one of those.
fn head_line(file: &mut FileDiff, line: &str) -> bool {
    if line.starts_with("new file mode ") {
        file.kind = Kind::New;
    } else if line.starts_with("deleted file mode ") {
        file.kind = Kind::Deleted;
    } else if line.starts_with("new mode ") {
        file.mode = true;
    } else if let Some(name) = line.strip_prefix("rename from ") {
        (file.kind, file.before) = (Kind::Renamed, Some(unquoted(name)));
    } else if let Some(name) = line.strip_prefix("rename to ") {
        file.path = unquoted(name);
    } else if let Some(name) = line.strip_prefix("--- ") {
        // A deleted file has a name only here when it is an unusual one.
        if let Some(name) = named(name, "a/")
            && file.kind == Kind::Deleted
        {
            file.path = name;
        }
    } else if let Some(name) = line.strip_prefix("+++ ") {
        if let Some(name) = named(name, "b/") {
            file.path = name;
        }
    } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
        file.binary = true;
    } else {
        return !line.starts_with("diff --git ");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(side: Side, old: usize, new: usize, text: &str) -> Line {
        Line { side, old, new, text: text.into(), last: false }
    }

    #[test]
    fn a_changed_file_has_its_lines_with_their_numbers() {
        let patch = "diff --git a/src/a b.rs b/src/a b.rs\nindex 1..2 100644\n--- a/src/a b.rs\t\n+++ b/src/a b.rs\t\n@@ -3,3 +3,4 @@ fn main() {\n one\n-two\n+2\n+2.5\n three\n@@ -20 +21,0 @@\n-gone\n\\ No newline at end of file\n";
        let files = parse(patch);
        assert_eq!(files.len(), 1);
        let f = &files[0];
        assert_eq!((f.path.as_str(), f.before.as_deref(), f.kind, f.added, f.removed), ("src/a b.rs", None, Kind::Changed, 2, 2));
        assert_eq!(f.hunks[0].place, "fn main() {");
        assert_eq!(f.hunks[0].lines, [line(Side::Both, 3, 3, "one"), line(Side::Old, 4, 0, "two"), line(Side::New, 0, 4, "2"), line(Side::New, 0, 5, "2.5"), line(Side::Both, 5, 6, "three")]);
        assert_eq!(f.hunks[0].end(), (6, 7));
        assert_eq!(f.hunks[1].lines, [Line { last: true, ..line(Side::Old, 20, 0, "gone") }]);
        // Nothing of the new file is in it: line 21 is the one above.
        assert_eq!(f.hunks[1].end(), (21, 22));
    }

    #[test]
    fn lines_that_look_like_the_start_of_a_file_are_lines() {
        let patch = "diff --git a/x.sql b/x.sql\n--- a/x.sql\n+++ b/x.sql\n@@ -1,3 +1,3 @@\n--- a comment\n+++ b/another\n diff --git a/q b/q\n-@@ -1 +1 @@\n+\n";
        let files = parse(patch);
        assert_eq!(files.len(), 1);
        let texts: Vec<_> = files[0].hunks[0].lines.iter().map(|l| (l.side, &*l.text)).collect();
        assert_eq!(texts, [(Side::Old, "-- a comment"), (Side::New, "++ b/another"), (Side::Both, "diff --git a/q b/q"), (Side::Old, "@@ -1 +1 @@"), (Side::New, "")]);
    }

    #[test]
    fn new_deleted_renamed_and_binary_files() {
        let patch = "diff --git a/new.txt b/new.txt\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hello\r\n\
            diff --git a/old.txt b/old.txt\ndeleted file mode 100644\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n\
            diff --git a/from here.md b/to there.md\nsimilarity index 100%\nrename from from here.md\nrename to to there.md\n\
            diff --git a/logo.png b/logo.png\nindex 1..2 100644\nBinary files a/logo.png and b/logo.png differ\n\
            diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n\
            diff --git a/empty b/empty\nnew file mode 100644\nindex 0..0\n";
        let files = parse(patch);
        let about: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.kind, f.binary, f.added, f.removed)).collect();
        assert_eq!(about, [
            ("new.txt", Kind::New, false, 1, 0),
            ("old.txt", Kind::Deleted, false, 0, 1),
            ("to there.md", Kind::Renamed, false, 0, 0),
            ("logo.png", Kind::Changed, true, 0, 0),
            ("run.sh", Kind::Changed, false, 0, 0),
            ("empty", Kind::New, false, 0, 0),
        ]);
        assert_eq!(files.iter().map(|f| f.mode).collect::<Vec<_>>(), [false, false, false, false, true, false]);
        assert_eq!(files[2].before.as_deref(), Some("from here.md"));
        assert_eq!(&*files[0].hunks[0].lines[0].text, "hello", "without the sign that ends lines on Windows");
        assert_eq!((files[0].hunks[0].old, files[0].hunks[0].end()), (0, (1, 2)));
    }

    #[test]
    fn unusual_names_come_in_quotes() {
        let patch = "diff --git \"a/tab\\there \\303\\274.txt\" \"b/tab\\there \\303\\274.txt\"\nold mode 100644\nnew mode 100755\n\
            diff --git \"a/say \\\"hi\\\"\" \"b/say \\\"hi\\\"\"\ndeleted file mode 100644\n--- \"a/say \\\"hi\\\"\"\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let names: Vec<_> = parse(patch).into_iter().map(|f| f.path).collect();
        assert_eq!(names, ["tab\there \u{fc}.txt", "say \"hi\""]);
    }

    #[test]
    fn a_patch_that_was_cut_off_shows_what_there_is() {
        let whole = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n-x\n+y\n z\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-1\n+2\n";
        for end in 0..=whole.len() {
            let files = parse(&whole[..end]);
            assert!(files.len() <= 2 && files.iter().all(|f| !f.path.is_empty()), "cut at {end}");
        }
        assert_eq!(parse(whole).len(), 2);
        assert_eq!(parse("not a patch\n@@ -1 +1 @@\n+x\n"), []);
    }
}
