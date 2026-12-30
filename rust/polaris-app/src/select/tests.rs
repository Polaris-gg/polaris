use super::*;

const BOX: Rectangle = Rectangle { x: 100.0, y: 50.0, width: 200.0, height: 40.0 };

#[test]
fn a_point_is_before_after_or_in_a_text() {
    assert_eq!(side(Point::new(150.0, 10.0), BOX, false), Side::Before);
    assert_eq!(side(Point::new(150.0, 90.0), BOX, false), Side::After);
    assert_eq!(side(Point::new(150.0, 60.0), BOX, false), Side::At(Point::new(50.0, 10.0)));
    // In the margin beside a line: the nearest end of that line, which the hit test finds.
    assert_eq!(side(Point::new(20.0, 60.0), BOX, false), Side::At(Point::new(-80.0, 10.0)));
    // A cell reads after the cells to its left and before those to its right.
    assert_eq!(side(Point::new(20.0, 60.0), BOX, true), Side::Before);
    assert_eq!(side(Point::new(320.0, 60.0), BOX, true), Side::After);
    assert_eq!(side(Point::new(150.0, 60.0), BOX, true), Side::At(Point::new(50.0, 10.0)));
}

#[test]
fn a_double_click_takes_a_word_the_blanks_or_one_mark() {
    let text = "let total_ms = sum(a, b);";
    assert_eq!(word(text, 5), (4, 12), "an underscore is part of the word");
    assert_eq!(word(text, 4), (4, 12));
    assert_eq!(word(text, 3), (3, 4), "the blank between two words");
    assert_eq!(word(text, 18), (18, 19), "one mark, not the run of them");
    assert_eq!(word(text, text.len()), (text.len(), text.len()));
    // "é" is two bytes: a place inside it counts as its start.
    assert_eq!(word("caf\u{e9} au lait", 4), (0, 5));
}

fn at(at: usize) -> Caret {
    Caret { at, back: false }
}

#[test]
fn a_drag_selects_letters_and_a_double_click_whole_words() {
    let text = "one two three";
    assert_eq!(range(text, at(2), at(9), Grain::Letter, true), Some((2, 9)));
    assert_eq!(range(text, at(9), at(2), Grain::Letter, true), Some((2, 9)), "dragged backwards");
    assert_eq!(range(text, at(5), at(5), Grain::Letter, true), None);
    // A double click: the word under the pointer, also when its last letter's right half was hit.
    assert_eq!(range(text, at(5), at(5), Grain::Word, true), Some((4, 7)));
    assert_eq!(range(text, Caret { at: 7, back: true }, Caret { at: 7, back: true }, Grain::Word, true), Some((4, 7)));
    assert_eq!(range(text, at(7), at(7), Grain::Word, true), Some((7, 8)), "on the blank after it");
    // Dragged on from a double click: whole words at both ends, and no blank after the last.
    assert_eq!(range(text, at(5), at(9), Grain::Word, true), Some((4, 13)));
    assert_eq!(range(text, at(5), at(7), Grain::Word, true), Some((4, 7)));
    // A text the pointer is only level with takes no word of its own.
    assert_eq!(range(text, at(0), at(0), Grain::Word, false), None);
    assert_eq!(range(text, at(13), at(13), Grain::Word, false), None);
}

#[test]
fn a_triple_click_selects_the_block_it_is_on() {
    let text = "one two three";
    assert_eq!(range(text, at(5), at(5), Grain::Block, true), Some((0, 13)));
    assert_eq!(range(text, at(0), at(0), Grain::Block, false), None, "the block above stays out");
    // Dragged on over the next block: all of this one, from where it started.
    assert_eq!(range(text, at(0), at(13), Grain::Block, false), Some((0, 13)));
}

#[test]
fn a_quote_is_found_in_the_texts_of_its_reply() {
    let texts = ["Two ways", "Use a mutex, see the docs.", "Or a channel.", "let a = 1;", "let b = 2;"];
    let parts = |quote: &str| covered(&texts, quote).into_iter().zip(texts).map(|(part, text)| part.map(|(a, b)| &text[a..b])).collect::<Vec<_>>();
    assert_eq!(parts("a mutex"), [None, Some("a mutex"), None, None, None]);
    // Over several texts, however they were joined when they were copied.
    assert_eq!(parts("the docs.\nOr a channel.\n\nlet a"), [None, Some("the docs."), Some("Or a channel."), Some("let a"), None]);
    // What "Reply" quotes is the Markdown.
    assert_eq!(parts("## Two ways\n\n1. Use a **mutex**, see [the docs](https://example.com).\n2. Or…"), [Some("Two ways"), Some("Use a mutex, see the docs."), Some("Or"), None, None]);
    // The word itself before the same letters in a longer one, wherever that stands.
    let texts = ["the latest", "a test"];
    assert_eq!(covered(&texts, "test"), [None, Some((2, 6))]);
    assert_eq!(covered(&texts, "lat"), [Some((4, 7)), None], "a part of a word when there is nothing else");
    assert_eq!(covered(&texts, "tests"), [None, None]);
    assert_eq!(covered(&["a => b"], "=>"), [Some((2, 4))], "signs");
    assert_eq!(covered(&["caf\u{e9} \u{a0}au\u{a0} lait"], "caf\u{e9} au"), [Some((0, 12))], "the blanks that pad code are not in a selection, but marked with it");
    assert!(covered(&[], "a").is_empty() && covered(&["a"], " ") == [None]);
}

#[test]
fn a_quote_that_was_gone_to_pulses_twice_and_fades() {
    let at = |s: f32| strength(s, false).unwrap();
    assert_eq!(at(0.0), 0.0);
    let all = 1.5 * PULSE + HOLD + FADE;
    assert!((all - 3.0).abs() < 0.001);
    // Up, down, up again, and there it stays until it fades.
    let (up, down) = (at(0.62), at(0.92));
    assert!(up > 0.3 && down < 0.1, "{up} {down}");
    assert!((at(1.5) - PEAK).abs() < 0.001 && (at(2.0) - PEAK).abs() < 0.001);
    assert!(at(2.8) < PEAK && at(2.99) < 0.05);
    assert_eq!(strength(all, false), None);
    // Without motion it is there at once.
    assert_eq!(strength(0.0, true), Some(PEAK));
    assert_eq!(strength(1.0, true), Some(PEAK));
}

#[test]
fn the_list_goes_to_a_quote_once_its_reply_is_laid_out() {
    let area = |y: f32| Rectangle { x: 0.0, y, width: 100.0, height: 20.0 };
    let heard = |spot: &mut Spot, top: Option<f32>| spot.heard = vec![Heard { bounds: area(900.0), text: "Use a mutex".into(), chips: vec![], top }];
    let mut spot = Spot { key: 7, source: 3, quote: "mutex".into(), stage: Stage::Going(Instant::now(), false), still: false, asking: true, heard: vec![], found: vec![] };
    let track = Track { key: 7, top: 40.0, offset: 0.0, view: 600.0, to: 0.0, goal: None, ..Default::default() };
    // Nothing is laid out yet: it waits.
    assert_eq!(spot.step(track, |_| panic!()), (true, true));
    // Found, but where its line is comes with the next answer.
    heard(&mut spot, None);
    assert_eq!(spot.step(track, |_| panic!()), (true, true));
    assert_eq!(spot.found, [(area(900.0), 6, 11)]);
    let mut goal = 0.0;
    heard(&mut spot, Some(904.0));
    assert_eq!(spot.step(track, |g| goal = g), (true, true));
    assert_eq!(goal, 904.0 - 40.0 - 120.0, "120 px below the top of the list");
    // On its way, then there.
    heard(&mut spot, Some(904.0));
    spot.step(Track { offset: 300.0, to: 744.0, ..track }, |_| panic!());
    assert!(matches!(spot.stage, Stage::Going(_, true)));
    heard(&mut spot, Some(904.0));
    assert_eq!(spot.step(Track { offset: 744.0, to: 744.0, ..track }, |_| panic!()), (true, true));
    assert!(matches!(spot.stage, Stage::There(_)));
    // A held mark asks for another drawing only when it moved.
    spot.stage = Stage::Held;
    heard(&mut spot, None);
    assert_eq!(spot.step(track, |_| panic!()), (true, false));
    // A reply that shows other words is gone to, and nothing is marked.
    let mut other = Spot { quote: "semaphore".into(), stage: Stage::Going(Instant::now(), false), found: vec![], ..spot };
    heard(&mut other, None);
    other.step(track, |g| goal = g);
    assert_eq!(goal, 900.0 - 40.0 - 120.0);
    heard(&mut other, None);
    assert_eq!(other.step(track, |_| panic!()), (false, true));
}

fn text_with_a_chip() -> (Rich<'static, (), ()>, State<()>) {
    let spans: Vec<Span<'static, (), Font>> = vec![Span::new("See "), Span::new("\u{a0}\u{a0}queue\u{2060}.\u{2060}ts\u{a0}\u{2060}"), Span::new(" now")];
    let icon = crate::file_icons::file_icon(crate::theme::Tokens::dark(), "queue.ts", 14.0);
    let face = text::Highlight { background: Color::BLACK.into(), border: Default::default() };
    let chip = Chip { spans: 1..2, icon, side: 14.0, inset: 6.0, height: 17.0, faces: Some([face; 2]), copy: Some("src/queue.ts:3".into()), tip: iced::widget::space().into(), on_press: Box::new(|_| ()) };
    text_with(spans, chip)
}

fn text_with(spans: Vec<Span<'static, (), Font>>, chip: Chip<'static, ()>) -> (Rich<'static, (), ()>, State<()>) {
    let text = spans.iter().map(|s| s.text.as_ref()).collect();
    let state = State { spans: spans.clone(), span_pressed: None, paragraph: Paragraph::default(), text, starts: vec![0], hover: Hover::Away, modifiers: Default::default() };
    (rich(spans, Color::BLACK).chips(vec![chip]), state)
}

#[test]
fn a_link_is_copied_as_its_words() {
    let spans: Vec<Span<'static, (), Font>> = vec![Span::new("See "), Span::new("\u{a0}\u{a0}\u{2060}"), Span::new("the "), Span::new("docs"), Span::new(" now")];
    let icon = crate::icons::icon("globe", 14.0, Color::BLACK);
    let chip = Chip { spans: 1..4, icon, side: 14.0, inset: 3.0, height: 18.0, faces: None, copy: None, tip: iced::widget::space().into(), on_press: Box::new(|_| ()) };
    let (mut rich, state) = text_with(spans, chip);
    let at = |words: &str| state.text.find(words).unwrap();
    assert_eq!(rich.copied(&state, 0, state.text.len()), "See the docs now");
    assert_eq!(rich.copied(&state, at("e docs"), at("cs now")), "e do");
    assert_eq!(covered(&[&state.text], "See the docs"), [Some((0, at(" now")))]);
    // All its words have the dots under the pointer, and the room for its picture none.
    assert_eq!(rich.dotted(), 0..0);
    rich.hovered_link = Some(1);
    assert_eq!(rich.dotted(), 2..4);
}

#[test]
fn a_chip_is_copied_as_what_it_stands_for() {
    let (rich, state) = text_with_a_chip();
    let at = |words: &str| state.text.find(words).unwrap();
    assert_eq!(rich.copied(&state, 0, state.text.len()), "See src/queue.ts:3 now");
    // Some of its letters stand for all of it, its edge for nothing.
    assert_eq!(rich.copied(&state, at("eue"), state.text.len()), "src/queue.ts:3 now");
    assert_eq!(rich.copied(&state, 0, at("queue")), "See ");
    assert_eq!(rich.copied(&state, at(" now"), state.text.len()), " now");
    // And a quote with it is found where it is seen, all of the chip with it.
    let chips = [("src/queue.ts:3".to_owned(), state.spans[1].text.to_string()), ("src/queue.ts".to_owned(), "other.ts".to_owned())];
    let quote = as_shown("See src/queue.ts:3", chips.iter());
    assert_eq!(covered(&[&state.text], &quote), [Some((0, at(" now")))]);
}

#[test]
fn a_chip_tells_after_a_rest_and_not_once_it_was_pressed() {
    let start = Instant::now();
    let later = start + REST;
    let on = Hover::Away.on(Some(1), start);
    assert_eq!((on, on.tip()), (Hover::Rests(1, start), None));
    assert_eq!(on.on(Some(1), start + REST / 2), on, "still resting");
    let told = on.on(Some(1), later);
    assert_eq!((told.tip(), told.on(Some(1), later).tip()), (Some(1), Some(1)));
    // The next one rests anew, and beside them there is nothing.
    assert_eq!(told.on(Some(0), later), Hover::Rests(0, later));
    assert_eq!(told.on(None, later), Hover::Away);
    assert_eq!(Hover::Done(1).on(Some(1), later).tip(), None);
    assert_eq!(Hover::Done(1).on(None, later).on(Some(1), later), Hover::Rests(1, later));
}

#[test]
fn copied_parts_join_as_they_are_laid_out() {
    let piece = |sep, text: &str, source| Piece { sep, text: text.to_owned(), source };
    let pieces = [piece(Sep::Block, "Title", Some(4)), piece(Sep::Block, "First line", Some(4)), piece(Sep::Line, "second", Some(4)), piece(Sep::Line, "a", Some(4)), piece(Sep::Cell, "b", Some(4))];
    assert_eq!(join(&pieces), "Title\n\nFirst line\nsecond\na\tb");
    assert_eq!(join(&[]), "");
    // All of one message: it can be cited. Of two, or with a text that names none: not.
    assert_eq!(one_source(&pieces), Some(4));
    assert_eq!(one_source(&[piece(Sep::Block, "a", Some(4)), piece(Sep::Block, "b", Some(6))]), None);
    assert_eq!(one_source(&[piece(Sep::Block, "a", Some(4)), piece(Sep::Block, "b", None)]), None);
    assert_eq!(one_source(&[]), None);
    // The padding of an inline code chip is not part of what is copied.
    assert_eq!(cut("run \u{a0}cargo test\u{a0} now", 0, 22), "run cargo test now");
    assert_eq!(cut("abc", 2, 9), "", "out of range");
}

#[test]
fn bytes_map_to_the_lines_of_the_buffer() {
    // Three lines of 3, 0 and 2 bytes behind line feeds, the second ending in "\r\n".
    let starts = [0, 4, 6];
    assert_eq!(cursor(&starts, 0), cosmic_text::Cursor::new(0, 0));
    assert_eq!(cursor(&starts, 3), cosmic_text::Cursor::new(0, 3));
    assert_eq!(cursor(&starts, 4), cosmic_text::Cursor::new(1, 0));
    assert_eq!(cursor(&starts, 7), cosmic_text::Cursor::new(2, 1));
}
