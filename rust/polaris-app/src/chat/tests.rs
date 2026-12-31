use super::pane::*;
use super::*;

#[test]
fn a_step_of_the_agents_list_has_its_mark_and_its_time() {
    use polaris_core::todo::Status::*;
    // A misspelt name would show as a dot.
    for name in ["list-todo", task_mark(Completed), task_mark(Running), task_mark(Pending)] {
        assert!(crate::icons::known(name), "no icon named {name}");
    }
    assert_eq!(task_time(Some(3_200), Completed), "3.2s");
    assert_eq!(task_time(None, Running), "now");
    assert_eq!(task_time(None, Pending), "");
    // Completed in the same moment it was written: no time to tell.
    assert_eq!(task_time(None, Completed), "");
}

#[test]
fn a_block_of_code_can_wrap_otherwise_than_the_others() {
    let mut blocks = Blocks::default();
    assert!(blocks.wraps(1));
    blocks.turned.insert(1);
    assert_eq!((blocks.wraps(1), blocks.wraps(2)), (false, true));
    // Where code does not wrap by itself, the same switch makes one block wrap.
    blocks.straight = true;
    assert_eq!((blocks.wraps(1), blocks.wraps(2)), (true, false));
}

fn tool(name: &str) -> Message {
    Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: None, is_error: false }
}

#[test]
fn a_subagents_last_words_stand_without_marks() {
    let sub = |status: SubStatus, said: &str| -> Subagent {
        let steps = [Message::Assistant { text: said.into(), at: None }];
        serde_json::from_value(serde_json::json!({"id": "s", "title": "Read the tide log", "status": status, "doing": "Running ls *.log | grep '**'", "steps": steps})).unwrap()
    };
    let line = |status, said| sub_line(&sub(status, said));
    assert_eq!(line(SubStatus::Completed, "The water was highest at **12:00**, see `tide.log`.\n\nMore below.").as_deref(), Some("The water was highest at 12:00, see tide.log."));
    assert_eq!(line(SubStatus::Failed, "## What I _found_").as_deref(), Some("What I found"));
    assert_eq!(line(SubStatus::Completed, "- [One](https://example.com) of two").as_deref(), Some("One of two"));
    // Nothing to read in it: the row says how it ended instead.
    assert_eq!(line(SubStatus::Completed, "---"), None);
    assert_eq!(line(SubStatus::Running, "**So far**").as_deref(), Some("Running ls *.log | grep '**'"), "a command stays as it is");
}

/// The words a reply's paragraphs would draw.
fn shown(reply: &Reply) -> String {
    let style = markdown::Style::from_palette(iced::Theme::Dark.palette());
    let mut said = Vec::new();
    for item in reply.content.items() {
        if let markdown::Item::Paragraph(text) = item {
            said.push(text.spans(style).iter().map(|s| s.text.as_ref()).collect::<String>());
        }
    }
    said.join("\n")
}

#[test]
fn a_reply_shows_its_words_while_they_arrive() {
    let mut whole = String::new();
    let mut reply: Option<Reply> = None;
    for k in 1..=6 {
        let chunk = format!("step {k} ");
        whole.push_str(&chunk);
        match reply.as_mut() {
            Some(r) => r.push_str(&chunk, &whole),
            None => reply = Some(Reply::parse(&chunk)),
        }
        assert_eq!(shown(reply.as_ref().unwrap()).trim(), whole.trim(), "after chunk {k}");
    }
}

#[test]
fn the_column_keeps_clear_of_the_details_card() {
    // The Electron window at 1366 px: a main area of 1104.
    assert_eq!(lane_frame(1104.0, true, LANE), (44.0, 736.0));
    assert_eq!(lane_frame(1104.0, false, LANE), (184.0, 736.0));
    // Wide enough for both: centered.
    assert_eq!(lane_frame(1500.0, true, LANE), (382.0, 736.0));
    // Beside the right panel at 1366 px the chat has 564: the column takes all but 20 px a side.
    assert_eq!(lane_frame(564.0, false, LANE), (20.0, 524.0));
    // Too narrow: the column gives way, never the 20 px at its left.
    assert_eq!(lane_frame(1000.0, true, LANE), (20.0, 656.0));
    assert_eq!(lane_frame(30.0, false, LANE).1, 0.0);
    // As wide as the settings let it be, up to the window's edges or the details card.
    let [wide, full] = [ChatWidth::Wide, ChatWidth::Full].map(ChatWidth::most);
    assert_eq!((ChatWidth::default().most(), lane_frame(1500.0, false, wide)), (LANE, (174.0, 1152.0)));
    assert_eq!((lane_frame(1500.0, false, full), lane_frame(1500.0, true, full)), ((20.0, 1460.0), (20.0, 1156.0)));
}

#[test]
fn the_details_card_needs_a_readable_column_beside_it() {
    // 640 for the column, 20 + 32 around it, 280 + 12 for the card.
    assert!(details_fit(984.0));
    assert!(!details_fit(983.0));
    assert!(!details_fit(564.0), "beside the right panel in a 1366 px window it opens from its button");
}

#[test]
fn durations_read_short() {
    assert_eq!([duration(0), duration(42), duration(192), duration(3840)], ["0s", "42s", "3m 12s", "1h 4m"]);
}

#[test]
fn only_the_turns_latest_thought_leads() {
    let think = || Message::Thinking { text: "x".into() };
    let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
    let msgs = vec![user(), think(), tool("Bash"), think(), user(), think()];
    assert_eq!(turn_thoughts(&msgs, 1), vec![1, 3]);
    assert_eq!(turn_thoughts(&msgs, 3), vec![1, 3]);
    assert_eq!(turn_thoughts(&msgs, 5), vec![5]);
}

#[test]
fn a_steer_is_part_of_the_turn_it_steered() {
    let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
    let steer = || Message::User { text: "no, the other file".into(), attachments: vec![], at: None, steer: true };
    let think = || Message::Thinking { text: "x".into() };
    // The thoughts before and after it are one turn's.
    let msgs = vec![user(), think(), steer(), think(), user(), think()];
    assert_eq!(turn_thoughts(&msgs, 1), vec![1, 3]);
    assert_eq!(turn_thoughts(&msgs, 5), vec![5]);
}

#[test]
fn failed_sends_are_spotted() {
    let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
    let err = || Message::Error { text: "boom".into() };
    let reply = || Message::Assistant { text: "ok".into(), at: None };
    assert!(send_failed(&[user(), err()], 0));
    assert!(!send_failed(&[user(), reply(), err()], 0));
    assert!(!send_failed(&[user()], 0), "still running is not failed");
    assert!(!send_failed(&[user(), user(), err()], 0));
}

#[test]
fn a_message_shows_the_time_of_day_it_was_sent() {
    // 5 December 2026, 17:50 UTC.
    let at = 20_792 * 86_400 + 17 * 3600 + 50 * 60;
    assert_eq!(clock(at, 0), "5:50 PM");
    // Which keys send is up to the settings; Ctrl+Enter begins a thread beside the next one.
    assert!(matches!([on_enter(false, false, true), on_enter(true, false, false), on_enter(true, false, true)], [Msg::Send, Msg::SendOther, Msg::SendAway]));
    assert!(matches!([on_enter(false, true, true), on_enter(true, true, false), on_enter(true, true, true)], [Msg::NewLine, Msg::Send, Msg::Send]));
    assert_eq!(clock(at, 3600), "6:50 PM");
    assert_eq!(clock(at, -18 * 3600), "11:50 PM", "the day before, west of Greenwich");
    assert_eq!([clock(20_792 * 86_400, 0), clock(20_792 * 86_400 + 12 * 3600 + 5 * 60, 0)], ["12:00 AM", "12:05 PM"]);
}

#[test]
fn a_box_is_found_in_the_text_by_its_place_on_the_page() {
    let text = "# To do\r\n\r\n- [ ] one\r\n  - [x] two\r\n    1. [ ] three\r\n- no box\r\n\r\n> - [X] four\r\n\r\n```md\r\n- [ ] not one\r\n```\r\n\r\n| a |\r\n| - |\r\n| [ ] |\r\n";
    let found: Vec<&str> = boxes(text).into_iter().map(|at| text[at - 1..].lines().next().unwrap()).collect();
    assert_eq!(found, ["[ ] one", "[x] two", "[ ] three", "[X] four"]);
    assert_eq!(drawn_boxes(Reply::parse(text).content.items()), 4);
}

#[test]
fn nested_numbered_lists_count_in_letters_and_numerals() {
    assert_eq!([alpha(1), alpha(26), alpha(27), alpha(52), alpha(53)], ["a", "z", "aa", "az", "ba"]);
    assert_eq!([roman(1), roman(4), roman(9), roman(14), roman(2026)], ["i", "iv", "ix", "xiv", "mmxxvi"]);
    assert_eq!(roman(0), "0");
}

#[test]
fn a_reply_keeps_its_tables_as_it_arrives() {
    let mut reply = Reply::parse("| a | b |\n|---|---|\n");
    assert_eq!(reply.tables.len(), 1);
    assert!(reply.tables[0].rows.is_empty());
    let whole = "| a | b |\n|---|---|\n| 1 | 2 |\n";
    reply.push_str("| 1 | 2 |\n", whole);
    assert_eq!((reply.tables.len(), reply.tables[0].rows.len()), (1, 1));
    // A block is known by its text alone.
    assert_eq!(block_key("x"), block_key("x"));
    assert_ne!(block_key("x"), block_key("y"));
}

#[test]
fn inline_code_copies_itself() {
    let mut code = iced::advanced::text::Span::<'static, markdown::Uri>::new("cargo test");
    code.highlight = Some(iced::advanced::text::Highlight { background: Background::Color(Color::BLACK), border: Border::default() });
    let plain = iced::advanced::text::Span::<'static, markdown::Uri>::new("run ");
    let out = copyable_spans(vec![plain, code], Color::WHITE, 12.0, 22.75);
    assert_eq!(out[0].link, None);
    assert_eq!(out[1].link.as_deref(), Some("polaris-copy:cargo test"), "the copy is the code alone");
    assert_eq!(out[1].text, "\u{a0}cargo test\u{a0}");
    assert_eq!(out[1].size, Some(iced::Pixels(12.0)));
    assert_eq!(out[1].line_height, Some(iced::widget::text::LineHeight::Absolute(22.75.into())), "its line is as high as the others");
    assert!(matches!(<CopyViewer as markdown::Viewer<'_, Msg>>::on_link_click(out[1].link.clone().unwrap()), Msg::CopyCode(c) if c == "cargo test"));
}
