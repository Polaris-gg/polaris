use super::*;
use polaris_core::diff::parse;

/// Two places in one file, and the end of it, before and after without a line break.
const PATCH: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -4,4 +4,5 @@\n four\n-five\n-six\n+5\n+6\n+6.5\n seven\n@@ -20 +21 @@\n-end\n\\ No newline at end of file\n+the end\n\\ No newline at end of file\ndiff --git a/b.txt b/b.txt\nnew file mode 100644\n--- /dev/null\n+++ b/b.txt\n@@ -0,0 +1,2 @@\n+one\n+\n";
const SIZES: Sizes = Sizes { head: 32.0, row: 20.0, gap: 24.0, foot: 8.0, code: 13.0, cell: 8.0 };

fn line(hunk: u32, at: u32) -> Row {
    Row::Line { hunk, at }
}

/// A file with nothing between its lines.
fn place(file: &FileDiff, open: bool, top: f32, s: &Sizes, split: bool, wrap: bool, width: f32) -> Placed {
    super::place(file, open, top, s, split, wrap, width, &[])
}

fn pair(hunk: u32, old: u32, new: u32) -> Row {
    Row::Pair { hunk, old, new }
}

#[test]
fn each_line_has_a_row_and_what_is_left_out_has_one_together() {
    let files = parse(PATCH);
    let (old, new) = (Row::End { old: true, new: false }, Row::End { old: false, new: true });
    let mut one = vec![Row::Gap { hunk: 0, lines: 3 }];
    one.extend((0..7).map(|at| line(0, at)));
    one.extend([Row::Gap { hunk: 1, lines: 12 }, line(1, 0), old, line(1, 1), new]);
    assert_eq!(rows(&files[0], false), one);
    assert_eq!(rows(&files[1], false), [line(0, 0), line(0, 1)]);
    // How much follows the last line is known once somebody looked.
    let looked = |lines: usize| rows(&FileDiff { lines: Some(lines), ..files[1].clone() }, false).last().copied();
    assert_eq!((looked(2), looked(5)), (Some(line(0, 1)), Some(Row::Gap { hunk: 1, lines: 3 })));
}

#[test]
fn beside_each_other_new_lines_stand_where_the_old_ones_were() {
    let files = parse(PATCH);
    assert_eq!(rows(&files[0], true), [
        Row::Gap { hunk: 0, lines: 3 },
        pair(0, 0, 0),
        pair(0, 1, 3),
        pair(0, 2, 4),
        pair(0, NONE, 5),
        pair(0, 6, 6),
        Row::Gap { hunk: 1, lines: 12 },
        pair(1, 0, 1),
        Row::End { old: true, new: true },
    ]);
    let tones = |row: Row| [0, 1].map(|c| tone(&files[0], row, true, c));
    assert_eq!(tones(pair(0, 1, 3)), [Tone::Deleted, Tone::Added]);
    assert_eq!(tones(pair(0, NONE, 5)), [Tone::Empty, Tone::Added]);
    assert_eq!(tones(pair(0, 6, 6)), [Tone::Page, Tone::Page]);
    // New lines first, as a patch may have them.
    let turned = parse("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n+new\n-old\n");
    assert_eq!(rows(&turned[0], true), [pair(0, NONE, 0), pair(0, 1, NONE)]);
}

#[test]
fn a_file_without_lines_says_why() {
    let words = |f: FileDiff| rows(&f, false);
    let new = || FileDiff::new("x".into());
    assert_eq!(words(FileDiff { part: Part::None, ..new() }), [Row::Words("Loading\u{2026}")]);
    assert_eq!(words(FileDiff { binary: true, ..new() }), [Row::Words("This is not a text file.")]);
    assert_eq!(words(FileDiff { kind: Kind::Renamed, mode: true, ..new() }), [Row::Words("Its name changed, nothing in it did.")]);
    assert_eq!(words(FileDiff { mode: true, ..new() }), [Row::Words("Only its permissions changed.")]);
    assert_eq!(words(FileDiff { kind: Kind::New, ..new() }), [Row::Words("This file is empty.")]);
}

#[test]
fn rows_stand_under_each_other_and_are_found_again() {
    let files = parse(PATCH);
    // Room for eight letters beside the numbers, less for each side.
    let (_, wide) = (0, 134.0);
    let a = place(&files[0], true, 100.0, &SIZES, false, true, wide);
    assert_eq!((a.tops[1], a.tops[2], a.digits), (24.0, 44.0, 3));
    assert_eq!(a.tops.len(), a.rows.len() + 1);
    assert_eq!(a.bottom, 100.0 + 32.0 + 2.0 * 24.0 + 11.0 * 20.0 + 8.0);
    let b = place(&files[1], false, a.bottom, &SIZES, false, true, wide);
    assert_eq!((b.bottom - b.top, b.rows.len()), (32.0, 0), "a closed one is only its head");
    for (row, top) in a.tops.iter().enumerate().take(a.rows.len()) {
        assert_eq!((row_at(&a, *top), row_at(&a, top + 19.0)), (Some(row), Some(row)));
    }
    assert_eq!((row_at(&a, -1.0), row_at(&a, a.tops[a.rows.len()])), (None, None));
    let bottom = a.bottom;
    let placed = [a, b];
    assert_eq!([99.0, 100.0, bottom - 1.0, bottom, bottom + 31.0, bottom + 32.0].map(|y| file_at(&placed, y)), [None, Some(0), Some(0), Some(1), Some(1), None]);
}

#[test]
fn a_long_line_takes_several_rows_or_moves_to_the_side() {
    let long = format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-short\n+{}\n", "word ".repeat(20));
    let file = &parse(&long)[0];
    // 40 letters of room: 6 cells of numbers, the seam, and a cell at both sides of the code.
    let width = 6.0 * 8.0 + SEAM + 8.0 + 40.0 * 8.0 + 8.0;
    let folded = place(file, true, 0.0, &SIZES, false, true, width);
    assert_eq!((folded.tops.as_slice(), folded.wide), (&[0.0, 20.0, 80.0][..], [0, 0]));
    let straight = place(file, true, 0.0, &SIZES, false, false, width);
    assert_eq!((straight.tops.as_slice(), straight.wide), (&[0.0, 20.0, 40.0][..], [100, 0]));
    // Beside each other the longer side says how tall the row is.
    let beside = place(file, true, 0.0, &SIZES, true, true, width * 2.0 + 2.0);
    assert_eq!(beside.tops, [0.0, 60.0]);
    let beside = place(file, true, 0.0, &SIZES, true, false, width * 2.0 + 2.0);
    assert_eq!((beside.tops.as_slice(), beside.wide), (&[0.0, 20.0][..], [5, 100]));
}

#[test]
fn what_is_selected_is_the_code_of_one_side_alone() {
    let files = parse(PATCH);
    let open = [true, true];
    let selected = |split: bool, column: usize, ends: (Spot, Spot)| {
        let view = diff_view(Tokens::dark(), &files, &open, (0, 1), |_| ()).split(split);
        let placed = files.iter().map(|f| place(f, true, 0.0, &SIZES, split, true, 800.0)).collect();
        let picked = Some(Picked { column, grain: Grain::Letter, first: ends, ends });
        view.selected(&State { placed, picked, ..State::default() })
    };
    let spot = |file: usize, row: usize, at: usize| Spot { file, row, at };
    assert_eq!(selected(false, 0, (spot(0, 1, 2), spot(0, 1, 4))), "ur");
    assert_eq!(selected(false, 0, (spot(0, 1, 2), spot(0, 4, 1))), "ur\nfive\nsix\n5", "what went and what came, as it stands there");
    // Over what is left out and into the next file, down to an empty line.
    assert_eq!(selected(false, 0, (spot(0, 6, 0), spot(1, 1, 0))), "6.5\nseven\nend\nthe end\none\n");
    assert_eq!(selected(true, 0, (spot(0, 1, 0), spot(0, 5, 5))), "four\nfive\nsix\nseven");
    assert_eq!(selected(true, 1, (spot(0, 1, 0), spot(0, 5, 5))), "four\n5\n6\n6.5\nseven");
    assert_eq!(selected(false, 0, (spot(0, 1, 2), spot(0, 1, 2))), "", "a click selects nothing");
}

#[test]
fn a_line_of_a_whole_file_is_marked() {
    let file = [FileDiff::whole("a.txt".into(), &format!("one\n{}\nthree\n", "word ".repeat(20)))];
    let bare = Sizes { head: 0.0, ..SIZES };
    // As above: 40 letters of room.
    let width = 6.0 * 8.0 + SEAM + 8.0 + 40.0 * 8.0 + 8.0;
    let marked = |file: &[FileDiff; 1], mark: Option<usize>| {
        let made = For { list: 0, version: 0, bare: true, width, split: false, wrap: true, scale: 1.0, font: Font::MONOSPACE, notes: 0 };
        let state = State { made: Some(made), sizes: bare, placed: vec![place(&file[0], true, 0.0, &bare, false, true, width)], ..State::default() };
        let view = file_view(Tokens::dark(), file, (0, 0), mark, |_| ());
        view.marked(&state).map(|(row, room)| (row, room.y, room.height))
    };
    assert_eq!([marked(&file, Some(1)), marked(&file, Some(2)), marked(&file, None)], [Some((0, 0.0, 20.0)), Some((1, 20.0, 60.0)), None], "with all the rows it takes");
    assert_eq!([marked(&file, Some(99)), marked(&file, Some(0))], [Some((2, 80.0, 20.0)), None], "one after the end is the last one");
    assert_eq!(marked(&[FileDiff::whole("b".into(), "")], Some(1)), None, "a file with no lines has only words");
}

#[test]
fn a_comment_that_began_far_above_is_still_one() {
    let mut text = String::from("/* starts here\n");
    (0..CHUNK + 50).for_each(|n| text += &format!("+line {n}\n"));
    let patch = format!("diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,{} @@\n+{text}", CHUNK + 51);
    let file = &parse(&patch)[0];
    assert_eq!(file.hunks[0].lines.len(), CHUNK + 51);
    let runs = runs_of(&file.hunks[0], "rs", false, 0);
    assert!(runs[5].iter().all(|(_, kind)| *kind == code::Kind::Comment), "{:?}", runs[5]);
    // The next lines are colored for themselves, from a few lines above them on.
    assert_eq!(runs_of(&file.hunks[0], "rs", false, 1).len(), 51);
    assert_eq!(runs_of(&file.hunks[0], "rs", true, 0).len(), 0, "nothing was there before");
}
