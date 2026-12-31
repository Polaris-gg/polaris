use super::*;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ helpers

/// A page from Markdown: `¦` is the caret, `‹` and `›` stand around what is marked.
fn page(text: &str) -> Sheet {
    let mut sheet = Sheet::new(text);
    let mut place = |sign: char| {
        let (block, byte) = sheet.blocks().iter().enumerate().find_map(|(k, b)| Some((k, b.text().find(sign)?)))?;
        sheet.act(Act::Mark { from: At { block, byte }, to: At { block, byte: byte + sign.len_utf8() } }, Instant::now());
        sheet.act(Act::Erase { back: true, reach: Reach::Letter }, Instant::now());
        Some(At { block, byte })
    };
    let (caret, from, to) = (place('¦'), place('‹'), place('›'));
    let to = caret.or(to).unwrap_or_default();
    let mut fresh = Sheet::new(&sheet.text());
    // (Reading it again gives a page without steps, but an empty block at the end is not saved.)
    if fresh.blocks().len() < sheet.blocks().len() || fresh.blocks() != sheet.blocks() {
        fresh = sheet;
    }
    fresh.act(Act::Mark { from: from.unwrap_or(to), to }, Instant::now());
    fresh
}

/// The page with its caret, the other way round. The empty paragraph at the end is left out.
fn shown(sheet: &Sheet) -> String {
    let mut blocks: Vec<Block> = sheet.blocks().iter().map(|b| (**b).clone()).collect();
    let mut signs = vec![(sheet.caret(), '¦')];
    if let Some((from, to)) = sheet.marked() {
        signs = vec![(to, '›'), (from, '‹')];
    }
    for (at, sign) in signs {
        let look = blocks[at.block].look_at(at.byte);
        blocks[at.block].put(at.byte, vec![Run::new(sign, look)]);
    }
    write(&blocks)
}

/// The page after these acts, each a while after the one before.
fn after(text: &str, acts: impl IntoIterator<Item = Act>) -> String {
    let mut sheet = page(text);
    let mut now = Instant::now();
    for act in acts {
        now += Duration::from_secs(5);
        sheet.act(act, now);
    }
    shown(&sheet)
}

/// Letter by letter, as somebody types it; `\n` is Enter.
fn typed(sheet: &mut Sheet, words: &str) {
    for c in words.chars() {
        sheet.act(if c == '\n' { Act::Enter } else { Act::Type(c.to_string()) }, Instant::now());
    }
}

fn typing(text: &str, words: &str) -> String {
    let mut sheet = page(text);
    typed(&mut sheet, words);
    shown(&sheet)
}

const BACK: Act = Act::Erase { back: true, reach: Reach::Letter };
const FORTH: Act = Act::Erase { back: false, reach: Reach::Letter };

fn step(back: bool, reach: Reach, mark: bool) -> Act {
    Act::Step { back, reach, mark }
}

/// The blocks in short: their kind, how deep they are, and their words.
fn short(text: &str) -> Vec<String> {
    let blocks = read(text);
    let say = |(b, number): (&Block, u32)| {
        let kind = match &b.kind {
            Kind::Text => "p".into(),
            Kind::Heading(n) => format!("h{n}"),
            Kind::Bullet => "-".into(),
            Kind::Number(_) => format!("{number}."),
            Kind::Todo(done) => if *done { "x" } else { "o" }.into(),
            Kind::Code(language) => format!("code:{language}"),
            Kind::Divider => "line".into(),
        };
        format!("{}{}{kind} {}", if b.quote { "> " } else { "" }, "  ".repeat(b.depth), b.text())
    };
    blocks.iter().zip(numbers(&blocks)).map(|b| say(b).trim_end().to_owned()).collect()
}

/// A look in short: `b` bold, `i` italic, `s` struck out, `c` code, `@` a link.
fn flags(look: &Look) -> String {
    let flags = [(look.bold, 'b'), (look.italic, 'i'), (look.strike, 's'), (look.code, 'c')];
    let link = look.link.as_ref().map_or(String::new(), |to| format!("@{to}"));
    flags.iter().filter(|(on, _)| *on).map(|(_, c)| *c).collect::<String>() + &link
}

/// The runs of one line in short.
fn runs(text: &str) -> Vec<String> {
    read(text).first().map_or(vec![], |b| b.runs.iter().map(|r| format!("{}|{}", flags(&r.look), r.text)).collect())
}

// ------------------------------------------------------------------ Markdown

fn look(marks: &[Mark]) -> Look {
    let mut look = Look::default();
    marks.iter().for_each(|m| look.set(*m, true));
    look
}

#[test]
fn a_page_is_exported_as_the_electron_app_does_it() {
    let words = |parts: &[(&str, &[Mark])]| Block::of(Kind::Text, parts.iter().map(|(t, marks)| Run::new(*t, look(marks))).collect());
    let plan = [Block::new(Kind::Heading(2), "Goals"), words(&[("Ship it ", &[]), ("soon", &[Mark::Bold]), (".", &[])]), Block::new(Kind::Divider, "")];
    assert_eq!(export("Launch plan", &plan), "# Launch plan\n\n## Goals\n\nShip it **soon**.\n\n---\n");
    // Marks, a link around them, code with a backtick in it.
    let mut line = words(&[("site", &[Mark::Bold]), (" and ", &[]), ("a`b", &[Mark::Code]), (" and ", &[]), ("gone", &[Mark::Strike, Mark::Italic])]);
    line.runs[0].look.link = Some("https://example.com".into());
    assert_eq!(export("", &[line]), "[**site**](https://example.com) and `` a`b `` and *~~gone~~*\n");
    // Signs that were typed as text say nothing: only where they could, they get a backslash.
    assert_eq!(export("", &[Block::new(Kind::Text, "2 * 3 = [six]")]), "2 * 3 = [six]\n");
    assert_eq!(export("", &[Block::new(Kind::Text, "*so* a_b [x](y) `z` ~~w~~")]), "\\*so\\* a_b \\[x](y) \\`z\\` \\~\\~w\\~\\~\n");
    // Lists, one in the other, and one that begins with 3.
    let deep = |depth, kind, words| Block { depth, ..Block::new(kind, words) };
    let lists = [
        deep(0, Kind::Bullet, "one"),
        deep(1, Kind::Bullet, "one.a"),
        deep(0, Kind::Bullet, "two"),
        deep(0, Kind::Number(3), "third"),
        deep(0, Kind::Number(1), "fourth"),
        deep(0, Kind::Todo(true), "done"),
        deep(0, Kind::Todo(false), "todo"),
    ];
    assert_eq!(export("", &lists), "- one\n  - one.a\n- two\n\n3. third\n4. fourth\n\n- [x] done\n- [ ] todo\n");
    // Quotes, and code with its language.
    let quote = |words| Block { quote: true, ..Block::new(Kind::Text, words) };
    assert_eq!(export("", &[quote("first"), quote("second"), Block::new(Kind::Code("ts".into()), "const a = 1;")]), "> first\n>\n> second\n\n```ts\nconst a = 1;\n```\n");
    // Without empty paragraphs, and with nothing but a title.
    assert_eq!(export("", &[Block::new(Kind::Text, ""), Block::new(Kind::Text, "x"), Block::new(Kind::Text, "")]), "x\n");
    assert_eq!(export::<Block>(" Only a\ntitle ", &[]), "# Only a title\n");
    assert_eq!(export("Part *1* #", &[Block::new(Kind::Code(String::new()), "a ``` b")]), "# Part \\*1\\* \\#\n\n````\na ``` b\n````\n");
}

#[test]
fn a_file_is_named_after_the_title() {
    assert_eq!(file_name("Plan: a/b \"now\"?"), "Plan a b now.md");
    assert_eq!(file_name("  "), "Untitled doc.md");
    assert_eq!(file_name("..."), "Untitled doc.md");
    assert_eq!(file_name(&"ä".repeat(100)), format!("{}.md", "ä".repeat(80)));
}

#[test]
fn plain_text_from_before_keeps_its_lines() {
    assert_eq!(short(""), Vec::<String>::new());
    assert_eq!(short("one\ntwo\n\nthree\n"), ["p one\ntwo", "p three"]);
    // Two empty lines are an empty paragraph.
    assert_eq!(short("one\n\n\ntwo"), ["p one", "p", "p two"]);
    assert_eq!(short("\r\none\r\ntwo\r\n"), ["p one\ntwo"]);
    // A year at the beginning of a line in the middle of a paragraph is no list.
    assert_eq!(short("It began in\n2024. That was late."), ["p It began in\n2024. That was late."]);
    assert_eq!(short("Milk:\n- one\n- two\nThen home."), ["p Milk:", "- one", "- two", "p Then home."]);
    // Snake case, sums and paths stay what they are.
    assert_eq!(runs("a_b_c 2 * 3 * 4 ~/x ~ a* b"), ["|a_b_c 2 * 3 * 4 ~/x ~ a* b"]);
}

#[test]
fn markdown_of_others_is_read() {
    assert_eq!(short("# A #\nTitle\n===\nSub\n---\n#### Deep\n#tag"), ["h1 A", "h1 Title", "h2 Sub", "h3 Deep", "p #tag"]);
    let list = "1. One\n   ```sh\n   ls -l\n     x\n   ```\n2. Two\n\n   more\n   - [ ] a\n   - [x] b\n3. Three\n";
    assert_eq!(short(list), ["1. One", "  code:sh ls -l\n  x", "2. Two", "  p more", "  o a", "  x b", "3. Three"]);
    assert_eq!(numbers(&read("1. a\n   - x\n1. b\n1. c\n\ntext\n\n4. d\n4. e")), [1, 0, 2, 3, 0, 4, 5]);
    // Two spaces are enough to be under a number, and four are not too many.
    assert_eq!(short("1. a\n  - b\n10. c\n    - d\n        - e"), ["1. a", "  - b", "2. c", "  - d", "    - e"]);
    assert_eq!(short("> a\n> - b\n>\n> c\n\nd"), ["> p a", "> - b", "> p c", "p d"]);
    assert_eq!(short("- a\n  > b\n  > c\n- d"), ["- a", ">   p b\nc", "- d"]);
    assert_eq!(bars(&read("- a\n  > b\n- d\n\n> - e\n>   - f")), [None, Some(1), None, Some(0), Some(0)]);
    assert_eq!(short("text\n\n    let a = 1;\n\n    b\n\nend"), ["p text", "code: let a = 1;\n\nb", "p end"]);
    assert_eq!(short("| a | b |\n|---|---|\n| 1 | 2 |\n\nend"), ["code: | a | b |\n|---|---|\n| 1 | 2 |", "p end"]);
    assert_eq!(short("```\nnot closed\n# at all"), ["code: not closed\n# at all"]);
    assert_eq!(short("- ```js\n  a()\n  ```\n- b"), ["-", "  code:js a()", "- b"]);
    assert_eq!(short("***\n* * *\n- - -\n___"), ["line", "line", "line", "line"]);
}

#[test]
fn words_have_their_looks() {
    assert_eq!(runs("a **b *c* d** e"), ["|a ", "b|b ", "bi|c", "b| d", "| e"]);
    assert_eq!(runs("***a** b* _c_ __d__ ~~e~~"), ["bi|a", "i| b", "| ", "i|c", "| ", "b|d", "| ", "s|e"]);
    assert_eq!(runs("**not closed and *this* is"), ["|**not closed and ", "i|this", "| is"]);
    assert_eq!(runs("`a  b` ``c`d`` ` e"), ["c|a  b", "| ", "c|c`d", "| ` e"]);
    assert_eq!(runs("[a **b**](https://x.y/(z) \"T\") ![pic](p.png) <https://a.b> <me@b.cd>"), [
        "@https://x.y/(z)|a ", "b@https://x.y/(z)|b", "| ", "@p.png|pic", "| ", "@https://a.b|https://a.b", "| ", "@mailto:me@b.cd|me@b.cd",
    ]);
    assert_eq!(runs("see https://a.b/c_d_e. or (www.x.y) wwwhat http://"), ["|see ", "@https://a.b/c_d_e|https://a.b/c_d_e", "|. or (", "@https://www.x.y|www.x.y", "|) wwwhat http://"]);
    assert_eq!(runs("\\*a\\* &amp; &#65; &nope; [x] (y) \\q\\"), ["|*a* & A &nope; [x] (y) \\q\\"]);
    assert_eq!(runs("one  \ntwo\\\n   three"), ["|one\ntwo\nthree"]);
    // Two addresses with a sign that would make code of what stands between them.
    let link = |to: &str| Run::new("x", Look { link: Some(to.into()), ..Look::default() });
    let page = [Block::of(Kind::Text, vec![link("a`b"), Run::new(" and ", Look::default()), link("c`d")])];
    assert_eq!(write(&page), "[x](<a\\`b>) and [x](<c\\`d>)");
    assert_eq!(read(&write(&page)), page);
    // Signs without end take no time.
    let begun = Instant::now();
    for sign in ["[", "*a ", "`", "a* ", "**a*", "[a](", "[a](<", "<", "![", "(www.", "www.a)", "~~a", "- a\n", "> a\n", "a\n\n", "    a\n\n"] {
        assert!(!read(&sign.repeat(20_000)).is_empty());
    }
    // Nor do marks and links in one another.
    for (open, shut) in [("*a ", " a*"), ("[", "](b)")] {
        let runs = runs(&format!("{}x{}", open.repeat(9_000), shut.repeat(9_000)));
        assert!(runs.iter().any(|run| run.contains('x')), "{open}");
    }
    assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", begun.elapsed());
}

// ------------------------------------------------------------------ typing

#[test]
fn signs_make_blocks_while_they_are_typed() {
    for (words, page) in [
        ("# a", "# a¦"),
        ("### a", "### a¦"),
        ("- a\nb", "- a\n- b¦"),
        ("1. a\nb", "1. a\n2. b¦"),
        ("7. a\nb", "7. a\n8. b¦"),
        ("[] a\nb", "- [ ] a\n- [ ] b¦"),
        ("[x] a\nb", "- [x] a\n- [ ] b¦"),
        ("- [ ] a", "- [ ] a¦"),
        ("> a\nb", "> a\n>\n> b¦"),
        ("```rs\nlet\n  a", "```rs\nlet\n  a¦\n```"),
        ("``` a", "```\na¦\n```"),
        ("---a", "---\n\na¦"),
        ("#a - b 1. c", "#a - b 1. c¦"),
    ] {
        assert_eq!(typing("", words), page, "{words:?}");
    }
    // In front of words that are there already, too.
    assert_eq!(typing("¦word", "## "), "## ¦word");
    // Not in code.
    assert_eq!(typing("```\n¦\n```", "# **a** "), "```\n# **a** ¦\n```");
    // Backspace takes it back: the signs were meant.
    assert_eq!(after("", [Act::Type("#".into()), Act::Type(" ".into()), BACK]), "# ¦".replace("# ", "\\# "));
    assert_eq!(after("", [Act::Type("-".into()), Act::Type(" ".into()), Act::Type("a".into()), BACK]), "- ¦");
}

#[test]
fn signs_around_words_are_their_looks() {
    for (words, page) in [
        ("a **b** c", "a **b** c¦"),
        ("*a* b", "*a* b¦"),
        ("_a b_ c", "*a b* c¦"),
        ("__a__", "**a¦**"),
        ("~~a~~ b", "~~a~~ b¦"),
        ("`a b`c", "`a b`c¦"),
        ("(*a*)", "(*a*)¦"),
        ("snake_case_x 2*3*4", "snake_case_x 2\\*3\\*4¦"),
        ("** a** ", "\\*\\* a\\*\\* ¦"),
        ("see https://a.b/c. and", "see <https://a.b/c>. and¦"),
        ("www.x.y ", "[www.x.y](https://www.x.y) ¦"),
    ] {
        assert_eq!(typing("", words), page, "{words:?}");
    }
    assert_eq!(after("", [Act::Type("*a".into()), Act::Type("*".into()), BACK]), "\\*a\\*¦");
    // A look that was chosen is that of the next words, and of the next paragraph.
    assert_eq!(after("", [Act::Dress(Mark::Bold), Act::Type("a".into()), Act::Enter, Act::Type("b".into()), Act::Dress(Mark::Bold), Act::Type("c".into())]), "**a**\n\n**b**c¦");
    // What is typed at the end of a link is not part of it, and within it is.
    assert_eq!(typing("[a](b)¦", "c"), "[a](b)c¦");
    assert_eq!(typing("[a¦d](b)", "c"), "[ac¦d](b)");
    // Code at the end of a line is left with the arrow.
    assert_eq!(after("`a¦`", [Act::Type("b".into()), step(false, Reach::Letter, false), Act::Type("c".into())]), "`ab`c¦");
}

#[test]
fn enter_goes_on_with_what_it_is_in() {
    let enter = |text: &str| after(text, [Act::Enter]);
    assert_eq!(enter("a¦b"), "a\n\n¦b");
    assert_eq!(enter("# a¦"), "# a\n\n¦");
    assert_eq!(enter("# a¦b"), "# a\n\n# ¦b");
    assert_eq!(enter("# ¦a"), "\n\n# ¦a");
    assert_eq!(enter("- [x] a¦b"), "- [x] a\n- [ ] ¦b");
    assert_eq!(enter("- [x] ¦a"), "- [ ]\n- [x] ¦a");
    assert_eq!(enter("5. ¦a"), "5.\n6. ¦a");
    // What stands under an item goes with its second half.
    assert_eq!(enter("- a¦b\n  - c"), "- a\n- ¦b\n  - c");
    // An empty item: out, one after the other.
    assert_eq!(enter("- a\n  - ¦"), "- a\n- ¦");
    assert_eq!(enter("- a\n- ¦"), "- a\n\n¦");
    assert_eq!(enter("> a\n>\n> b¦"), "> a\n>\n> b\n>\n> ¦");
    assert_eq!(after("> a¦", [Act::Enter, Act::Enter]), "> a\n\n¦");
    // Under an item is a paragraph of it: the empty one after it is the next item.
    assert_eq!(after("1. a\n\n   b¦", [Act::Enter, Act::Enter]), "1. a\n\n   b\n\n2. ¦");
    // Code is left with the third one.
    assert_eq!(after("```\na¦\n```", [Act::Enter, Act::Enter, Act::Enter]), "```\na\n```\n\n¦");
    assert_eq!(after("a¦b", [Act::Break]), "a\\\n¦b");
    // With something marked, that goes.
    assert_eq!(enter("a‹b\n\nc›d"), "a\n\n¦d");
}

#[test]
fn backspace_first_takes_what_a_block_is() {
    let back = |text: &str| after(text, [BACK]);
    assert_eq!(back("äö¦ü"), "ä¦ü");
    assert_eq!(back("👩‍👩‍👧¦"), "¦");
    assert_eq!(back("- a\n- ¦b"), "- a\n\n  ¦b");
    assert_eq!(after("- a\n- ¦b", [BACK, BACK]), "- a¦b");
    assert_eq!(back("- ¦a"), "¦a");
    assert_eq!(back("a\n\n# ¦b"), "a\n\n¦b");
    assert_eq!(back("a\n\n¦b"), "a¦b");
    assert_eq!(back("a\n\n\n\n# ¦b"), "a\n\n# ¦b");
    assert_eq!(back("a\n\n> ¦b"), "a\n\n¦b");
    assert_eq!(back("> a\n>\n> ¦b"), "> a¦b");
    assert_eq!(back("a\n\n---\n\n¦b"), "a\n\n¦b");
    assert_eq!(back("¦a"), "¦a");
    assert_eq!(after("foo, bar. ¦", [Act::Erase { back: true, reach: Reach::Word }]), "foo, ¦");
    // Under an item that is none any more, the others come up.
    assert_eq!(back("- ¦a\n  - b"), "¦a\n\n- b");
    // The other key, at the end of a block.
    assert_eq!(after("a¦\n\n**b**", [FORTH]), "a¦**b**");
    assert_eq!(after("¦\n\n# b", [FORTH]), "# ¦b");
    assert_eq!(after("a¦\n\n---\n\nb", [FORTH]), "a¦\n\nb");
    assert_eq!(after("a¦", [FORTH]), "a¦");
}

#[test]
fn marked_blocks_are_taken_away_typed_over_and_dressed() {
    assert_eq!(after("a‹b\n\n# c›d", [BACK]), "a¦d");
    // The whole of the first one goes: the last stays a heading.
    assert_eq!(after("‹ab\n\n# c›d", [BACK]), "# ¦d");
    assert_eq!(after("# ab\n\n- c", [Act::All, Act::Type("x".into())]), "x¦");
    assert_eq!(after("a **‹bc›**", [Act::Type("x".into())]), "a **x¦**");
    assert_eq!(after("a ‹b c› d", [Act::Dress(Mark::Bold)]), "a ‹**b c›** d");
    assert_eq!(after("a ‹b *c*› d", [Act::Dress(Mark::Italic)]), "a ‹*b c›* d");
    assert_eq!(after("a *‹b c›* d", [Act::Dress(Mark::Italic)]), "a ‹b c› d");
    assert_eq!(after("a‹b\n\n```\nc\n```\n\nd›e", [Act::Dress(Mark::Strike)]), "a‹~~b~~\n\n```\nc\n```\n\n~~d›~~e");
    let made = |text: &str, kind: Kind| after(text, [Act::Make(kind)]);
    assert_eq!(made("‹a\n\nb›\n\nc", Kind::Number(1)), "1. ‹a\n2. b›\n\nc");
    assert_eq!(made("- ‹a\n- b›", Kind::Bullet), "‹a\n\nb›");
    assert_eq!(made("- ‹a\n- b›", Kind::Todo(false)), "- [ ] ‹a\n- [ ] b›");
    assert_eq!(made("‹a\n\nb\n\n›c", Kind::Heading(2)), "## ‹a\n\n## b\n\n›c");
    assert_eq!(made("‹a\n\n**b**›", Kind::Code(String::new())), "```\na\nb¦\n```");
    assert_eq!(made("a¦\n\nb", Kind::Divider), "a\n\n---\n\n¦b");
    assert_eq!(after("a\n\n‹b\n\n- c›", [Act::Quote]), "a\n\n> ‹b\n>\n> - c›");
    assert_eq!(after("> ‹b\n>\n> - c›", [Act::Quote]), "‹b\n\n- c›");
}

#[test]
fn tab_puts_items_under_the_one_above() {
    let tab = |text: &str| after(text, [Act::Deeper]);
    assert_eq!(tab("- a\n- ¦b\n  - c\n- d"), "- a\n  - ¦b\n    - c\n- d");
    assert_eq!(tab("- ¦a\n- b"), "- ¦a\n- b");
    assert_eq!(tab("- a\n  - ¦b"), "- a\n  - ¦b");
    assert_eq!(tab("1. a\n2. ‹b\n3. c›\n4. d"), "1. a\n   1. ‹b\n   2. c›\n2. d");
    assert_eq!(tab("a¦"), "a¦");
    assert_eq!(tab("```\n¦a\n```"), "```\n    ¦a\n```");
    let out = |text: &str| after(text, [Act::Higher]);
    assert_eq!(out("- a\n  - ¦b\n    - c\n  - d"), "- a\n- ¦b\n  - c\n  - d");
    assert_eq!(out("- ¦a\n  - b"), "¦a\n\n- b");
    // A box is ticked where it is; the caret stays.
    assert_eq!(after("a¦\n\n- [ ] b", [Act::Tick(1)]), "a¦\n\n- [x] b");
    assert_eq!(after("a¦\n\n- b", [Act::Tick(1), Act::Tick(9)]), "a¦\n\n- b");
}

#[test]
fn the_caret_goes_from_block_to_block() {
    let go = |text: &str, back, reach| after(text, [step(back, reach, false)]);
    assert_eq!(go("a\n\n---\n\n¦b", true, Reach::Letter), "a¦\n\n---\n\nb");
    assert_eq!(go("a¦\n\n---\n\nb", false, Reach::Letter), "a\n\n---\n\n¦b");
    assert_eq!(go("one¦ two, three", false, Reach::Word), "one two¦, three");
    assert_eq!(go("one two, ¦three", true, Reach::Word), "one ¦two, three");
    assert_eq!(go("a‹bc›d", true, Reach::Letter), "a¦bcd");
    assert_eq!(go("a‹bc›d", false, Reach::Letter), "abc¦d");
    assert_eq!(after("a¦b\n\nc", [step(false, Reach::Letter, true), step(false, Reach::Letter, true)]), "a‹b\n\n›c");
    // A line cannot hold it, and a place within a letter neither.
    let mut sheet = page("ä\n\n---\n\nb");
    sheet.act(Act::To { at: At { block: 1, byte: 0 }, mark: false }, Instant::now());
    assert_eq!(sheet.caret(), At { block: 2, byte: 0 });
    sheet.act(Act::To { at: At { block: 0, byte: 1 }, mark: false }, Instant::now());
    assert_eq!(sheet.caret(), At { block: 0, byte: 0 });
    sheet.act(Act::To { at: At { block: 99, byte: 9 }, mark: false }, Instant::now());
    assert_eq!(sheet.caret(), At { block: 2, byte: 1 });
}

#[test]
fn what_is_copied_here_is_the_same_when_it_is_put_back() {
    let paste = |text: &str, words: &str| after(text, [Act::Paste { text: words.into(), plain: false }]);
    let sheet = page("# T‹itle\n\n- a **b**\n  - [x] c›\n\nend");
    let words = sheet.copied().unwrap();
    assert_eq!(words, "itle\n\n- a b\n  [x] c");
    assert_eq!(paste("x¦y", &words), "x\n\n# itle\n\n- a **b**\n  - [x] c¦y");
    assert_eq!(page("a ‹**b** c› d").copied().as_deref(), Some("b c"));
    assert_eq!(paste("x ¦ y", "b c"), "x **b** c¦ y");
    // Somebody else's words are Markdown,
    assert_eq!(paste("x¦y", "1. a\n1. b\n"), "x\n\n1. a\n2. b¦y");
    assert_eq!(paste("x ¦y", " *a* "), "x  *a* ¦y");
    assert_eq!(paste("¦", "## A\r\n\r\ntext"), "## A\n\ntext¦");
    assert_eq!(paste("- a\n- ¦", "- b\n  - c"), "- a\n- b\n  - c¦");
    assert_eq!(paste("a¦b", "```\nc\n```"), "a\n\n```\nc\n```\n\n¦b");
    // but not in code, and not when they are to be plain.
    assert_eq!(paste("```\n¦\n```", "# a\n- b"), "```\n# a\n- b¦\n```");
    assert_eq!(after("¦", [Act::Paste { text: "# a\n- b".into(), plain: true }]), "\\# a\\\n\\- b¦");
    // An address over words is their link.
    assert_eq!(paste("a ‹b c› d", "https://x.y/z"), "a [b c](https://x.y/z)¦ d");
    assert_eq!(paste("a ¦", "https://x.y/z"), "a <https://x.y/z>¦");
}

#[test]
fn steps_are_taken_back() {
    let mut sheet = Sheet::new("");
    let mut now = Instant::now();
    let mut act = |sheet: &mut Sheet, act: Act, wait: u64| {
        now += Duration::from_millis(wait);
        sheet.act(act, now)
    };
    for c in "one two".chars() {
        assert!(act(&mut sheet, Act::Type(c.into()), 100));
    }
    act(&mut sheet, Act::Type("!".into()), 3000);
    assert!(!act(&mut sheet, step(true, Reach::Letter, false), 100));
    act(&mut sheet, Act::Type("?".into()), 100);
    assert_eq!(shown(&sheet), "one two?¦!");
    let mut seen = vec![];
    for _ in 0..5 {
        act(&mut sheet, Act::Undo, 100);
        seen.push(shown(&sheet));
    }
    assert_eq!(seen, ["one two¦!", "one two¦", "one¦", "¦", "¦"]);
    act(&mut sheet, Act::Redo, 100);
    act(&mut sheet, Act::Redo, 100);
    assert_eq!(shown(&sheet), "one two¦");
    // Something new: there is nothing to bring back any more.
    act(&mut sheet, Act::Enter, 100);
    act(&mut sheet, Act::Redo, 100);
    assert_eq!(shown(&sheet), "one two\n\n¦");
    // Letters that are erased together come back together.
    let mut sheet = page("- abc¦");
    for _ in 0..3 {
        act(&mut sheet, BACK, 100);
    }
    act(&mut sheet, BACK, 100);
    assert_eq!(shown(&sheet), "¦");
    act(&mut sheet, Act::Undo, 100);
    assert_eq!(shown(&sheet), "- ¦");
    act(&mut sheet, Act::Undo, 100);
    assert_eq!(shown(&sheet), "- abc¦");
}

#[test]
fn a_slash_offers_blocks() {
    let mut sheet = page("a ¦");
    typed(&mut sheet, "/h");
    assert_eq!(sheet.slash(), Some(Slash { at: At { block: 0, byte: 2 }, query: "h".into() }));
    typed(&mut sheet, "ead");
    let named = |query: &str| found(query).iter().map(|c| c.label).collect::<Vec<_>>();
    assert_eq!(named(&sheet.slash().unwrap().query), ["Heading 1", "Heading 2", "Heading 3"]);
    let pick = COMMANDS.iter().position(|c| c.label == "Heading 2").unwrap();
    sheet.act(Act::Pick(pick), Instant::now());
    assert_eq!((shown(&sheet).as_str(), sheet.slash()), ("## a ¦", None));
    sheet.act(Act::Undo, Instant::now());
    assert_eq!((shown(&sheet).as_str(), sheet.slash()), ("a /head¦", None));
    // Not within a word, not in code, and not when the caret only comes by.
    for (text, words) in [("a¦", "/"), ("```\n¦\n```", "/"), ("`a ¦`", "/"), ("¦", "/a ")] {
        let mut sheet = page(text);
        typed(&mut sheet, words);
        assert_eq!(sheet.slash(), None, "{text:?}");
    }
    let mut sheet = page("/usr¦");
    assert_eq!(sheet.slash(), None);
    sheet.act(BACK, Instant::now());
    assert_eq!(sheet.slash(), None);
    // Closed with Escape it stays closed, and Backspace over the slash closes it, too.
    for act in [Act::Shut, BACK] {
        let mut sheet = page("¦");
        typed(&mut sheet, "/");
        assert!(sheet.slash().is_some());
        sheet.act(act, Instant::now());
        typed(&mut sheet, "h");
        assert_eq!(sheet.slash(), None);
    }
    // A quote goes round, and a line comes after.
    let quote = COMMANDS.iter().position(|c| c.kind.is_none()).unwrap();
    let line = COMMANDS.iter().position(|c| c.kind == Some(Kind::Divider)).unwrap();
    for (text, pick, page) in [("a ¦", quote, "> a¦"), ("a ¦", line, "a\n\n---\n\n¦"), ("¦", line, "---\n\n¦")] {
        let mut sheet = self::page(text);
        typed(&mut sheet, "/");
        sheet.act(Act::Pick(pick), Instant::now());
        assert_eq!(shown(&sheet).replace("a ", "a"), page, "{text:?}");
    }
    assert_eq!(named("li"), ["Bulleted list", "Numbered list", "To-do list"]);
    assert_eq!(named("TO"), ["To-do list"]);
    assert_eq!(named("ode"), ["Code"]);
    assert_eq!(named("zebra"), Vec::<&str>::new());
    assert_eq!(found(" ").len(), 10);
}

// ------------------------------------------------------------------ whatever is done to it

/// The page without what is not saved: the looks of blanks, empty ends, and which of the empty
/// paragraphs stood where.
fn kept(blocks: &[Arc<Block>]) -> Vec<String> {
    let numbers = numbers(blocks);
    let blank = |b: &Block| b.kind == Kind::Text && b.text().trim_matches('\n').is_empty();
    let end = blocks.iter().rposition(|b| !blank(b)).map_or(0, |i| i + 1);
    let say = |(i, b): (usize, &Arc<Block>)| {
        let kind = match &b.kind {
            Kind::Number(_) => format!("number {}", numbers[i]),
            kind => format!("{kind:?}"),
        };
        let place = if blank(b) { String::new() } else { format!(" {} {}", b.depth, b.quote) };
        let mut letters: Vec<(char, Look)> = b.runs.iter().flat_map(|r| r.text.chars().map(|c| (c, if c.is_whitespace() { Look::default() } else { r.look.clone() }))).collect();
        let edge = |l: Option<&(char, Look)>| l.is_some_and(|(c, _)| if matches!(b.kind, Kind::Heading(_)) { c.is_whitespace() } else { *c == '\n' && !matches!(b.kind, Kind::Code(_)) });
        while edge(letters.last()) {
            letters.pop();
        }
        while matches!(b.kind, Kind::Heading(_)) && edge(letters.first()) {
            letters.remove(0);
        }
        let mut out = kind + &place;
        let mut look = None;
        for (c, l) in letters {
            if look.as_ref() != Some(&l) {
                out.push_str(&format!(" {}|", flags(&l)));
            }
            out.push(c);
            look = Some(l);
        }
        out
    };
    blocks[..end].iter().enumerate().map(say).collect()
}

#[test]
fn whatever_is_done_a_page_is_saved_as_it_is() {
    // Numbers that look random, the same ones each time.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut any = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as usize % n
    };
    let words = [
        "a", "b", "word", " ", "  ", "*", "**", "_", "__", "~", "~~", "`", "``", "[", "]", "](", "(", ")", "\\", "#", "# ", "- ", "+ ", "> ", "1. ", "1)", "2024. ", "---", "===", "|", "!", "<", ">", "&", "&amp;", "&#65;",
        ":", ".", "https://a.b/c", "www.a.b", "ä", "👩‍👧", "\u{a0}", "\t", "[ ] ", "/", "x](y) ", "<b>", "```", "\n",
    ];
    let marks = [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Code];
    let kinds = [Kind::Text, Kind::Heading(1), Kind::Heading(3), Kind::Bullet, Kind::Number(1), Kind::Number(4), Kind::Todo(true), Kind::Code("rs".into()), Kind::Divider];
    let (rounds, mut lost) = (150, 0);
    for round in 0..rounds {
        let mut sheet = Sheet::new("");
        let mut said = vec![];
        for _ in 0..60 {
            let block = any(sheet.blocks().len());
            let place = At { block, byte: any(sheet.blocks()[block].len() + 1) };
            let act = match any(26) {
                0..=8 => Act::Type(words[any(words.len())].into()),
                9 => Act::Enter,
                10 => Act::Break,
                11 => Act::Erase { back: any(2) == 0, reach: if any(2) == 0 { Reach::Word } else { Reach::Letter } },
                12..=14 => Act::To { at: place, mark: any(2) == 0 },
                15..=17 => Act::Dress(marks[any(4)]),
                18 => Act::Make(kinds[any(kinds.len())].clone()),
                19 => Act::Quote,
                20 | 21 => Act::Deeper,
                22 => Act::Higher,
                23 => Act::Paste { text: (0..any(8)).map(|_| words[any(words.len())]).collect(), plain: any(3) == 0 },
                24 => Act::Tick(block),
                _ => [Act::Undo, Act::Redo, Act::Pick(any(10)), Act::All, step(any(2) == 0, Reach::Word, true)][any(5)].clone(),
            };
            said.push(format!("{act:?}"));
            sheet.act(act, Instant::now());
            let text = sheet.text();
            let again = Sheet::new(&text);
            let (read, meant) = (kept(again.blocks()), kept(sheet.blocks()));
            if read != meant {
                let k = read.iter().zip(&meant).take_while(|(a, b)| a == b).count();
                // Only marks that change within a word may be lost, never what the words say.
                let plain = |s: &Sheet| kept(&s.blocks().iter().map(|b| Arc::new(unmarked(b))).collect::<Vec<_>>());
                if plain(&again) == plain(&sheet) && sheet.blocks().get(k).is_some_and(|b| changes_in_a_word(b)) {
                    lost += 1;
                    continue;
                }
                panic!("round {round}, block {k}\n{}\n----\n{text}\n----\n{:?}\n{:?}", said.join("\n"), read.get(k), meant.get(k));
            }
            if again.text() != text && !sheet.blocks().iter().any(|b| changes_in_a_word(b)) {
                panic!("round {round}\n{}\n----\n{text}\n----\n{}", said.join("\n"), again.text());
            }
        }
    }
    assert!(lost * 100 < rounds * 60, "{lost} of {}", rounds * 60);
}

fn unmarked(block: &Block) -> Block {
    let look = |look: &Look| Look { code: look.code, link: look.link.clone(), ..Look::default() };
    let runs = block.runs.iter().map(|r| Run::new(r.text.clone(), look(&r.look))).collect();
    Block { depth: block.depth, quote: block.quote, ..Block::of(block.kind.clone(), runs) }
}

/// (The blanks in code are as good as letters.)
fn changes_in_a_word(block: &Block) -> bool {
    let marks = |l: &Look| (l.bold, l.italic, l.strike);
    let ends = |r: &Run| !r.look.code && r.text.ends_with(char::is_whitespace);
    let begins = |r: &Run| !r.look.code && r.text.starts_with(char::is_whitespace);
    block.runs.windows(2).any(|r| marks(&r[0].look) != marks(&r[1].look) && !ends(&r[0]) && !begins(&r[1]))
}


// ------------------------------------------------------------------ texts as they stand

#[test]
fn a_plain_text_stays_as_it_stands() {
    let now = Instant::now();
    for text in ["", "a", "a\n", "\n\n", "---\nname: x\n---\n\n# A *b*\n\n- c  \n\t- d\n```\n", "a\r\nb\r\n", "\u{a0}\u{2028}"] {
        let mut sheet = Sheet::plain(text);
        assert_eq!(sheet.text(), text);
        // One line a block, and nothing is anything else.
        assert_eq!(sheet.blocks().len(), text.matches('\n').count() + 1);
        for act in [Act::Dress(Mark::Bold), Act::Make(Kind::Bullet), Act::Quote, Act::Tick(0), Act::Pick(0), Act::Shut] {
            assert!(!sheet.act(act, now));
        }
        assert_eq!(sheet.text(), text);
        // Lines that are typed end as the others do.
        sheet.act(Act::All, now);
        sheet.act(Act::Step { back: false, reach: Reach::Letter, mark: false }, now);
        sheet.act(Act::Enter, now);
        sheet.act(Act::Type("x".into()), now);
        let end = if text.contains('\r') { "\r\n" } else { "\n" };
        assert_eq!(sheet.text(), format!("{text}{end}x"));
        sheet.act(Act::Undo, now);
        sheet.act(Act::Undo, now);
        assert_eq!(sheet.text(), text);
    }
}

#[test]
fn signs_typed_into_a_plain_text_are_letters() {
    let now = Instant::now();
    let mut sheet = Sheet::plain("");
    for line in ["# a", "- b", "/", "```sh", "**c** https://a.b ", "---"] {
        for c in line.chars() {
            sheet.act(Act::Type(c.to_string()), now);
        }
        assert!(sheet.slash().is_none());
        sheet.act(Act::Enter, now);
    }
    assert_eq!(sheet.text(), "# a\n- b\n/\n```sh\n**c** https://a.b \n---\n");
    assert!(sheet.blocks().iter().all(|b| b.kind == Kind::Text && b.runs.iter().all(|r| r.look == Look::default())));
    // What is copied is put back as it is, also from a document, and in the middle of a line.
    sheet.act(Act::Mark { from: At { block: 1, byte: 2 }, to: At { block: 3, byte: 3 } }, now);
    assert_eq!(sheet.copied().as_deref(), Some("b\n/\n```"));
    sheet.act(Act::Paste { text: "**x**\r\n\r\n- y".into(), plain: false }, now);
    assert_eq!(sheet.text(), "# a\n- **x**\n\n- ysh\n**c** https://a.b \n---\n");
    assert_eq!(sheet.caret(), At { block: 3, byte: 3 });
    // All of it goes at once.
    sheet.act(Act::All, now);
    sheet.act(Act::Erase { back: true, reach: Reach::Letter }, now);
    assert_eq!((sheet.text().as_str(), sheet.is_blank()), ("", true));
}

#[test]
fn lines_of_a_plain_text_go_in_and_out() {
    let now = Instant::now();
    let at = |block, byte| At { block, byte };
    let mut sheet = Sheet::plain("a:\n  b\n\n\tc\nd");
    // A new line begins as far in as the one before it.
    sheet.act(Act::To { at: at(1, 3), mark: false }, now);
    sheet.act(Act::Enter, now);
    sheet.act(Act::Type("x".into()), now);
    assert_eq!((sheet.text().as_str(), sheet.caret()), ("a:\n  b\n  x\n\n\tc\nd", at(2, 3)));
    sheet.act(Act::Undo, now);
    sheet.act(Act::Undo, now);
    // Marked lines go in together, but no empty one, nor one of which only the beginning is reached.
    sheet.act(Act::Mark { from: at(0, 1), to: at(4, 0) }, now);
    assert!(sheet.act(Act::Deeper, now));
    assert_eq!(sheet.text(), "  a:\n    b\n\n  \tc\nd");
    assert_eq!(sheet.marked(), Some((at(0, 3), at(4, 0))));
    // And out again, as far as each can.
    assert!(sheet.act(Act::Higher, now));
    assert!(sheet.act(Act::Higher, now));
    assert_eq!(sheet.text(), "a:\nb\n\nc\nd");
    assert!(!sheet.act(Act::Higher, now));
    // Without a mark the blanks come where the caret is, up to the next even place.
    sheet.act(Act::To { at: at(0, 1), mark: false }, now);
    sheet.act(Act::Deeper, now);
    assert_eq!((sheet.text().as_str(), sheet.caret()), ("a :\nb\n\nc\nd", at(0, 2)));
    sheet.act(Act::Deeper, now);
    assert_eq!(sheet.text(), "a   :\nb\n\nc\nd");
    // Backspace at the beginning of a line joins it with the one above.
    sheet.act(Act::To { at: at(1, 0), mark: false }, now);
    sheet.act(Act::Erase { back: true, reach: Reach::Letter }, now);
    assert_eq!((sheet.text().as_str(), sheet.caret()), ("a   :b\n\nc\nd", at(0, 5)));
}

#[test]
fn tab_goes_in_as_the_text_does() {
    let tab = |text: &str| {
        let mut sheet = Sheet::plain(text);
        sheet.act(Act::Deeper, Instant::now());
        let begins = sheet.text().replace(text, "");
        sheet.act(Act::Higher, Instant::now());
        assert_eq!(sheet.text(), text);
        begins
    };
    assert_eq!(tab("a\n  b\n    c\n  d"), "  ");
    assert_eq!(tab("a\n    b\n        c\n    d"), "    ");
    assert_eq!(tab("a\n\tb\n\t\tc\n  d"), "\t");
    assert_eq!(tab("a\n        b\n                c"), "        ");
    assert_eq!(tab("nothing goes in\nhere"), "  ");
}

#[test]
fn the_caret_stays_with_its_line_when_the_text_is_read_again() {
    let at = |block, byte| At { block, byte };
    let mut before = Sheet::plain("one\ntwo\nthree");
    before.act(Act::To { at: at(1, 2), mark: false }, Instant::now());
    let stands = |text: &str| {
        let mut now = Sheet::plain(text);
        now.stand_as(&before);
        assert_eq!((now.moves(), now.edits()), (before.moves(), 0));
        now.caret()
    };
    assert_eq!(stands("zero\none\ntwo\nthree"), at(2, 2));
    assert_eq!(stands("one\nt\nthree"), at(1, 1));
    assert_eq!(stands("one"), at(0, 2));
    assert_eq!(stands(""), at(0, 0));
}
