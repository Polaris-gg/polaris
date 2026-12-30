use super::*;

fn label(name: &str, summary: &str) -> String {
    super::label(name, summary, None)
}
fn live_label(m: &Message) -> String {
    super::live_label(m, None)
}
fn user() -> Message {
    Message::User { text: "go".into(), attachments: vec![], at: None, steer: false }
}
fn steer() -> Message {
    Message::User { text: "no, the other file".into(), attachments: vec![], at: None, steer: true }
}
fn say(s: &str) -> Message {
    Message::Assistant { text: s.into(), at: None }
}
fn files() -> Message {
    Message::Changes { files: vec![polaris_core::model::FileChange { path: "a.rs".into(), added: 1, removed: 0 }] }
}

#[test]
fn calls_that_start_subagents_get_a_row_of_their_own() {
    let call = |id: &str, done: bool| Message::Tool { id: id.into(), name: if id.starts_with("agent") { "Agent" } else { "Read" }.into(), summary: id.into(), output: done.then(|| "ok".to_owned()), is_error: false };
    let msgs = [user(), call("a", true), call("agent1", true), call("agent2", true), call("b", true), call("c", true), say("done"), Message::Worked { secs: 9, stopped: false }];
    let sub = |id: &str| id.starts_with("agent").then_some(false);
    // The turn's fold is open: the steps around the agents keep to their own rows.
    let open = |key: usize| key == TURN_KEY + 1;
    assert_eq!(
        rows_with(&msgs, 0, false, &open, &sub, &|_| false),
        [
            Row::Message { at: 0, settled: true },
            Row::Fold { at: 1, secs: 9, open: true },
            Row::Step { at: 1 },
            Row::Subagents { range: 2..4, open: false },
            Row::Group { range: 4..6, open: false },
            Row::Message { at: 6, settled: true },
        ]
    );
    // Opened under its own key, and folded away with the rest of a finished turn's work.
    let both = |key: usize| key == TURN_KEY + 1 || key == SUB_KEY + 2;
    assert!(rows_with(&msgs, 0, false, &both, &sub, &|_| false).contains(&Row::Subagents { range: 2..4, open: true }));
    assert!(!rows_with(&msgs, 0, false, &|_| false, &sub, &|_| false).iter().any(|r| matches!(r, Row::Subagents { .. })));
    // Without subagents the same calls are plain steps of one group.
    assert!(rows(&msgs, 0, false, &open).contains(&Row::Group { range: 1..6, open: false }));
    // While the turn runs, agents at work are what it is doing: no "Thinking" under them.
    let running = [user(), call("agent1", false)];
    let at_work = |id: &str| id.starts_with("agent").then_some(true);
    assert_eq!(rows_with(&running, 0, true, &|_| false, &at_work, &|_| false), [Row::Message { at: 0, settled: true }, Row::Working, Row::Subagents { range: 1..2, open: false }]);
    // Once they are done and nothing else has come, the turn thinks again.
    assert_eq!(rows_with(&running, 0, true, &|_| false, &sub, &|_| false).last(), Some(&Row::Thinking { range: None, open: false }));
}

#[test]
fn what_woke_the_agent_begins_a_turn_as_a_prompt_does() {
    let step = |id: &str| Message::Tool { id: id.into(), name: "Read".into(), summary: id.into(), output: Some(String::new()), is_error: false };
    let worked = |secs| Message::Worked { secs, stopped: false };
    let mut msgs = vec![user(), step("a"), say("The build runs."), worked(9)];
    msgs.push(background::notice(&msgs, &[], 100));
    // It is no step, stands on its own, and the turn it begins has its head and its fold.
    let first = [msg(0), Row::Fold { at: 1, secs: 9, open: false }, msg(2)];
    let woke = |rest: &[Row]| [&first[..], &[Row::Woke { at: 4 }], rest].concat();
    assert_eq!(rows(&msgs, 0, true, &|_| false), woke(&[Row::Working, Row::Thinking { range: None, open: false }]));
    msgs.extend([step("b"), step("c"), say("It is built."), worked(5)]);
    assert_eq!(rows(&msgs, 0, false, &|_| false), woke(&[Row::Fold { at: 5, secs: 5, open: false }, msg(7)]));
    let open = |key: usize| key == TURN_KEY + 5;
    assert_eq!(rows(&msgs, 0, false, &open), woke(&[Row::Fold { at: 5, secs: 5, open: true }, Row::Group { range: 5..7, open: false }, msg(7)]));
    // The words before it are the last of their turn, and can be answered or forked.
    assert!(!is_work(&msgs[4]) && msgs[4].starts_turn());
}

#[test]
fn a_plan_gets_a_card_that_no_fold_hides() {
    let step = |name: &str, id: &str, done: bool| Message::Tool { id: id.into(), name: name.into(), summary: String::new(), output: done.then(String::new), is_error: false };
    let planned = |id: &str| id == "p1";
    let with = |msgs: &[Message], live: bool, open: &dyn Fn(usize) -> bool| rows_with(msgs, 0, live, open, &|_| None, &planned);
    let msgs = [user(), step("Read", "r1", true), step("ExitPlanMode", "p1", true), say("The plan is with you."), Message::Worked { secs: 9, stopped: false }];
    // Folded, the turn's steps are out of sight and the card is not.
    assert_eq!(with(&msgs, false, &|_| false), [msg(0), Row::Fold { at: 1, secs: 9, open: false }, Row::Plan { at: 2 }, msg(3)]);
    // Unfolded, the card stands under the steps that led to it.
    assert_eq!(with(&msgs, false, &|k| k == TURN_KEY + 1), [msg(0), Row::Fold { at: 1, secs: 9, open: true }, Row::Group { range: 1..3, open: false }, Row::Plan { at: 2 }, msg(3)]);
    // What the agent did after the plan is a list of its own, under the card.
    let msgs = [user(), step("ExitPlanMode", "p1", true), step("Read", "r1", true), say("done"), Message::Worked { secs: 5, stopped: false }];
    assert_eq!(with(&msgs, false, &|k| k == TURN_KEY + 1), [msg(0), Row::Fold { at: 1, secs: 5, open: true }, Row::Step { at: 1 }, Row::Plan { at: 1 }, Row::Step { at: 2 }, msg(3)]);
    // While the turn runs, the card shows as soon as the plan is in.
    let msgs = [user(), step("Read", "r1", true), step("ExitPlanMode", "p1", false)];
    assert_eq!(with(&msgs, true, &|_| false), [msg(0), Row::Working, Row::Live { range: 1..3, show: 2, open: false }, Row::Plan { at: 2 }]);
    // A turn that ends with its plan keeps the steps that led to it in sight, as its last.
    let msgs = [user(), step("Read", "r1", true), step("ExitPlanMode", "p1", true), Message::Worked { secs: 3, stopped: false }];
    assert_eq!(with(&msgs, false, &|_| false), [msg(0), Row::Fold { at: 1, secs: 3, open: false }, Row::Group { range: 1..3, open: false }, Row::Plan { at: 2 }]);
    // The call reads as what it did.
    assert_eq!(label("ExitPlanMode", "anything"), "Proposed a plan");
    assert_eq!(summary(&[step("Read", "r1", true), step("ExitPlanMode", "p1", true)]), ("hammer", "Read 1 file and proposed a plan".to_owned()));
    assert_eq!(summary(&[step("ExitPlanMode", "p1", true)]), ("pencil-ruler", "Proposed a plan".to_owned()));
    assert_eq!(slot(&[msg(0), Row::Plan { at: 2 }], 2), 1);
}

#[test]
fn a_mark_goes_ahead_of_the_first_row_at_or_after_its_message() {
    let rows = [
        Row::Message { at: 0, settled: true },
        Row::Fold { at: 1, secs: 3, open: false },
        Row::Message { at: 3, settled: true },
        Row::Message { at: 5, settled: true },
        Row::Working,
        Row::Thinking { range: None, open: false },
    ];
    assert_eq!(slot(&rows, 0), 0);
    assert_eq!(slot(&rows, 5), 3, "ahead of the prompt that began the next turn");
    assert_eq!(slot(&rows, 4), 3, "a message without a row of its own: ahead of the next that has one");
    assert_eq!(slot(&rows, 9), rows.len(), "after everything when nothing came after it");
}

#[test]
fn a_thread_shows_where_it_came_from_and_what_was_forked_from_it() {
    use polaris_core::model::{Fork, ProviderKind};
    let thread = |id: &str, fork: Option<(&str, usize)>| {
        let mut t = Thread::new(id.into(), "p".into(), ProviderKind::Claude, id.into(), 0);
        t.fork = fork.map(|(from, at)| Fork { from: from.into(), at, detached: false });
        t
    };
    let all = [thread("a", None), thread("b", Some(("a", 4))), thread("c", Some(("b", 4))), thread("d", Some(("a", 2))), thread("e", Some(("gone", 6)))];
    assert_eq!(fork_marks(&all[0], &all), [(2, ForkMark::To("d".into())), (4, ForkMark::To("b".into()))], "in the order they were forked at");
    assert_eq!(fork_marks(&all[1], &all), [(4, ForkMark::From(Some("a".into()))), (4, ForkMark::To("c".into()))], "where it came from goes first");
    assert_eq!(fork_marks(&all[4], &all), [(6, ForkMark::From(None))], "a source that was deleted cannot be opened");
    assert!(fork_marks(&all[3], &[]).iter().all(|(_, m)| *m == ForkMark::From(None)));
}

#[test]
fn a_handed_over_talk_is_marked_ahead_of_the_prompt_that_told_of_it() {
    use polaris_core::{lineage::Who, model::ProviderKind};
    let mut t = Thread::new("a".into(), "p".into(), ProviderKind::Claude, "a".into(), 0);
    let who = Who { provider: ProviderKind::Claude, model: None };
    let handoff = |at: usize| Handoff { from: Some("b".into()), at, upto: 9, by: who.clone(), to: who.clone(), text: "said".into(), heard: false };
    *t.messages = vec![user(), say("1"), user(), say("2")];
    // One before the second prompt, one while its turn ran, one after it.
    t.handoffs = vec![handoff(2), handoff(3), handoff(4)];
    assert_eq!(fork_marks(&t, &[]), [(2, ForkMark::Handoff(0)), (4, ForkMark::Handoff(1)), (4, ForkMark::Handoff(2))]);
    t.messages.extend([user(), say("3")]);
    assert_eq!(fork_marks(&t, &[]), [(2, ForkMark::Handoff(0)), (4, ForkMark::Handoff(1)), (4, ForkMark::Handoff(2))]);
    // Another agent that is picked for the thread has not taken over before it is sent something.
    t.handoffs = vec![Handoff { from: None, ..handoff(6) }];
    assert_eq!(fork_marks(&t, &[]), []);
    t.messages.push(user());
    assert_eq!(fork_marks(&t, &[]), [(6, ForkMark::Handoff(0))]);
}

fn think(s: &str) -> Message {
    Message::Thinking { text: s.into() }
}
/// A tool call that has not come back yet.
fn tool(name: &str) -> Message {
    Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: None, is_error: false }
}
fn done(name: &str) -> Message {
    Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: Some("ok".into()), is_error: false }
}
fn bad(name: &str) -> Message {
    Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: Some("no".into()), is_error: true }
}
fn call(name: &str, summary: &str) -> Message {
    Message::Tool { id: String::new(), name: name.into(), summary: summary.into(), output: Some("ok".into()), is_error: false }
}
fn msg(at: usize) -> Row {
    Row::Message { at, settled: true }
}
fn shut(msgs: &[Message], live: bool) -> Vec<Row> {
    rows(msgs, 0, live, &|_| false)
}

#[test]
fn a_running_turn_folds_nothing_and_ends_in_what_it_is_doing() {
    let msgs = vec![user(), think("plan"), done("Bash"), say("a"), tool("Read")];
    assert_eq!(
        shut(&msgs, true),
        vec![
            msg(0),
            Row::Working,
            // The thread's latest thought, on its own line over the group that holds it.
            Row::Thought { at: 1 },
            Row::Group { range: 1..3, open: false },
            Row::Message { at: 3, settled: false },
            Row::Live { range: 4..5, show: 4, open: false },
        ]
    );
    // The same thread at rest: no head, no live line, and the lone call is a row of its own.
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 1 }, Row::Group { range: 1..3, open: false }, msg(3), Row::Step { at: 4 }]);
}

#[test]
fn thinking_stands_in_while_no_step_says_more() {
    // Nothing has come yet.
    assert_eq!(shut(&[user()], true), vec![msg(0), Row::Working, Row::Thinking { range: None, open: false }]);
    // The answer is being written.
    assert_eq!(shut(&[user(), say("a")], true), vec![msg(0), Row::Working, Row::Message { at: 1, settled: false }, Row::Thinking { range: None, open: false }]);
    // A thought without words yet.
    assert_eq!(shut(&[user(), think(" ")], true), vec![msg(0), Row::Working, Row::Thinking { range: None, open: false }]);
    // The latest step failed: its group opens from "Thinking".
    let msgs = vec![user(), done("Read"), bad("Bash")];
    assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Thinking { range: Some(1..3), open: false }]);
    assert_eq!(rows(&msgs, 0, true, &|k| k == 1).last(), Some(&Row::Thinking { range: Some(1..3), open: true }));
}

#[test]
fn the_live_line_shows_what_runs_or_what_ran_last() {
    // A thought being thought shows in the line itself, not twice.
    assert_eq!(shut(&[user(), think("x")], true), vec![msg(0), Row::Working, Row::Live { range: 1..2, show: 1, open: false }]);
    // Then a tool runs: the thought keeps a line of its own over it.
    let msgs = vec![user(), think("x"), tool("Bash")];
    assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Thought { at: 1 }, Row::Live { range: 1..3, show: 2, open: false }]);
    // Opened, the list shows the thought.
    assert_eq!(rows(&msgs, 0, true, &|k| k == 1), vec![msg(0), Row::Working, Row::Live { range: 1..3, show: 2, open: true }]);
    // The tool came back and nothing followed: the line stays on it.
    assert_eq!(shut(&[user(), done("Bash")], true), vec![msg(0), Row::Working, Row::Live { range: 1..2, show: 1, open: false }]);
    // Of two calls the one still out is shown, wherever it is.
    assert_eq!(shut(&[user(), tool("Bash"), done("Read")], true)[2], Row::Live { range: 1..3, show: 1, open: false });
    // Steps the turn has written past, with one still out, keep a live line.
    assert_eq!(shut(&[user(), tool("Task"), say("meanwhile")], true), vec![msg(0), Row::Working, Row::Live { range: 1..2, show: 1, open: false }, Row::Message { at: 2, settled: false }]);
}

#[test]
fn a_thought_with_no_step_around_it_is_one_row() {
    // The answer is written under the thought that led to it: the thought's own line, and no
    // group that would say "Thought" under it.
    let msgs = vec![user(), think("plan"), say("a")];
    assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Thought { at: 1 }, Row::Message { at: 2, settled: false }, Row::Thinking { range: None, open: false }]);
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 1 }, msg(2)]);
    // So is one that is not the thread's latest.
    let msgs = vec![user(), think("a"), say("x"), think("b"), say("y")];
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 1 }, Row::Message { at: 2, settled: false }, Row::Thought { at: 3 }, msg(4)]);
    // One without words is no row at all, and does not make a group of the other.
    let msgs = vec![user(), think(" "), think("b"), say("y")];
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 2 }, msg(3)]);
    // Several keep their group, with the latest over it.
    let msgs = vec![user(), think("a"), think("b"), say("y")];
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Thought { at: 2 }, Row::Group { range: 1..3, open: false }, msg(3)]);
}

#[test]
fn a_steer_keeps_the_head_under_the_prompt_it_steered() {
    let msgs = vec![user(), done("Bash"), steer(), tool("Read")];
    assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Step { at: 1 }, msg(2), Row::Live { range: 3..4, show: 3, open: false }]);
}

#[test]
fn a_finished_turn_folds_to_its_last_answer() {
    let msgs = vec![user(), done("Bash"), say("a"), done("Read"), say("done"), Message::Worked { secs: 42, stopped: false }];
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 42, open: false }, msg(4)]);
    // Opened: every part, and only the last answer is settled.
    assert_eq!(
        rows(&msgs, 0, false, &|k| k == TURN_KEY + 1),
        vec![msg(0), Row::Fold { at: 1, secs: 42, open: true }, Row::Step { at: 1 }, Row::Message { at: 2, settled: false }, Row::Step { at: 3 }, msg(4)]
    );
    // A turn before the running one stays folded.
    let mut both = msgs.clone();
    both.extend([user(), tool("Bash")]);
    assert_eq!(shut(&both, true), vec![msg(0), Row::Fold { at: 1, secs: 42, open: false }, msg(4), msg(6), Row::Working, Row::Live { range: 7..8, show: 7, open: false }]);
}

#[test]
fn folds_keep_steers_changes_errors_and_the_latest_thought_in_sight() {
    let err = Message::Error { text: "boom".into() };
    let msgs = vec![user(), done("Bash"), say("a"), steer(), err.clone(), think("why"), done("Read"), say("done"), Message::Worked { secs: 3, stopped: false }];
    assert_eq!(folded_away(&msgs, 1, 9), vec![1..2, 2..3, 5..7]);
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 3, open: false }, msg(3), msg(4), Row::Thought { at: 5 }, msg(7)]);
    // The steps after the last answer fold away too.
    let msgs = vec![done("Bash"), say("a"), done("Read"), say("done"), done("Bash"), Message::Worked { secs: 3, stopped: false }];
    assert_eq!(folded_away(&msgs, 0, 6), vec![0..1, 1..2, 2..3, 4..5]);
    // No answer: the last steps show.
    let msgs = vec![done("Bash"), Message::Worked { secs: 3, stopped: false }];
    assert!(folded_away(&msgs, 0, 2).is_empty());
    assert_eq!(shut(&msgs, false), vec![Row::Fold { at: 0, secs: 3, open: false }, Row::Step { at: 0 }]);
}

#[test]
fn a_turn_that_was_stopped_stays_open_and_says_so() {
    let stopped = |secs: u64| Message::Worked { secs, stopped: true };
    let msgs = vec![user(), done("Bash"), say("a"), done("Read"), say("so far"), stopped(12), user()];
    assert_eq!(
        shut(&msgs, false),
        vec![msg(0), Row::Step { at: 1 }, Row::Message { at: 2, settled: false }, Row::Step { at: 3 }, msg(4), Row::Stopped { at: 5, early: false }, msg(6)]
    );
    // Stopped before anything had come.
    assert_eq!(shut(&[user(), stopped(0)], false), vec![msg(0), Row::Stopped { at: 1, early: true }]);
    // The files it had changed by then are on the card of what it had said.
    let mut msgs = vec![user(), say("so far"), stopped(3), files()];
    assert_eq!(shut(&msgs, false), vec![msg(0), msg(1), Row::Stopped { at: 2, early: false }]);
    assert_eq!(card_in(&msgs, 1), Some(3));
    msgs.remove(1);
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Stopped { at: 1, early: true }, msg(2)], "it had said nothing: they are on a card of their own");
}

#[test]
fn a_turns_files_are_on_the_card_of_its_last_answer() {
    let msgs = vec![user(), say("a"), done("Edit"), say("done"), Message::Worked { secs: 4, stopped: false }, files(), user(), say("b")];
    assert_eq!((card_in(&msgs, 1), card_in(&msgs, 3), card_in(&msgs, 7)), (None, Some(5), None));
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 4, open: false }, msg(3), msg(6), msg(7)]);
    // The answer is above what the timeline shows: the files keep a row of their own.
    assert_eq!(rows(&msgs, 4, false, &|_| false), vec![msg(5), msg(6), msg(7)]);
    // So they do in a turn without an answer.
    let msgs = vec![user(), done("Edit"), files()];
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Step { at: 1 }, msg(2)]);
    // A place that was kept free for them and is not needed is nothing at all.
    let worked = || Message::Worked { secs: 4, stopped: false };
    let msgs = vec![user(), say("a"), worked(), Message::Changes { files: vec![] }, user(), done("Edit"), worked(), Message::Changes { files: vec![] }];
    assert_eq!(card_in(&msgs, 1), None);
    assert_eq!(shut(&msgs, false), vec![msg(0), msg(1), msg(4), Row::Fold { at: 5, secs: 4, open: false }, Row::Step { at: 5 }]);
}

#[test]
fn a_compaction_is_a_line_and_no_step() {
    use polaris_core::compaction::{Compaction, note};
    let with = |before: Vec<Message>, news: &[Compaction], after: Vec<Message>| {
        let mut msgs = before;
        for n in news {
            note(&mut msgs, *n);
        }
        msgs.extend(after);
        msgs
    };
    let done_well = Compaction::Done { before: None, after: None };
    // While it runs it is what the turn is doing: nothing stands under it.
    let msgs = with(vec![user(), done("Bash"), done("Read")], &[Compaction::Running], vec![]);
    assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Group { range: 1..3, open: false }, Row::Compaction { at: 3, active: true }]);
    // Over, the agent goes on.
    let msgs = with(vec![user(), done("Bash")], &[Compaction::Running, done_well], vec![]);
    assert_eq!(shut(&msgs, true), vec![msg(0), Row::Working, Row::Step { at: 1 }, Row::Compaction { at: 2, active: false }, Row::Thinking { range: None, open: false }]);
    // The steps around it are lists of their own.
    let msgs = with(vec![user(), done("Bash"), done("Read")], &[done_well], vec![done("Bash"), done("Read"), say("done"), Message::Worked { secs: 9, stopped: false }]);
    let open = |k: usize| k == TURN_KEY + 1;
    let whole = vec![msg(0), Row::Fold { at: 1, secs: 9, open: true }, Row::Group { range: 1..3, open: false }, Row::Compaction { at: 3, active: false }, Row::Group { range: 4..6, open: false }, msg(6)];
    assert_eq!(rows(&msgs, 0, false, &open), whole);
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Fold { at: 1, secs: 9, open: false }, msg(6)], "it folds away with them");
    // With no other work in its turn it stays, and there is nothing to fold.
    let msgs = with(vec![user()], &[done_well], vec![say("done"), Message::Worked { secs: 9, stopped: false }]);
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Compaction { at: 1, active: false }, msg(2)]);
    // Nor when it was all there was to do.
    let msgs = with(vec![user()], &[done_well], vec![Message::Worked { secs: 9, stopped: false }]);
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Compaction { at: 1, active: false }]);
}

#[test]
fn a_turn_cut_short_shows_all_of_it() {
    // No "Worked" marker and nothing running: stopped within its first second, or the app closed.
    let msgs = vec![user(), done("Bash"), done("Read"), say("so far")];
    assert_eq!(shut(&msgs, false), vec![msg(0), Row::Group { range: 1..3, open: false }, msg(3)]);
}

#[test]
fn the_head_leads_when_the_running_turn_began_out_of_sight() {
    let msgs = vec![user(), done("Bash"), say("a"), tool("Read")];
    assert_eq!(rows(&msgs, 2, true, &|_| false), vec![Row::Working, Row::Message { at: 2, settled: false }, Row::Live { range: 3..4, show: 3, open: false }]);
}

#[test]
fn work_rows_that_follow_one_another_are_one_list() {
    let list = shut(&[user(), think("x"), tool("Bash")], true);
    assert_eq!(list.iter().map(Row::is_work).collect::<Vec<_>>(), [false, false, true, true]);
}

#[test]
fn a_group_reads_as_a_sentence() {
    let items = vec![done("Bash"), done("Read"), done("Bash"), think("x")];
    assert_eq!(summary(&items), ("hammer", "Ran 2 commands and read 1 file".to_owned()));
    assert_eq!(summary(&[done("Bash"), done("Bash")]), ("terminal", "Ran 2 commands".to_owned()));
    // Two edits of one file are one changed file; an edit that names none counts for itself.
    let items = vec![call("Edit", "src/a.rs"), done("Grep"), call("Write", "src/a.rs"), call("Edit", "src/b.rs"), done("Edit")];
    assert_eq!(summary(&items).1, "Changed 3 files and searched code 1 time");
    // At most two kinds are named, commands and edits first; the rest is counted.
    let items = vec![done("Read"), done("Grep"), done("Bash"), done("WebSearch"), done("Edit"), done("mcp__notes__list")];
    assert_eq!(summary(&items).1, "Ran 1 command, changed 1 file, and performed 4 other actions");
    let items = vec![done("Read"), done("Grep"), done("WebFetch")];
    assert_eq!(summary(&items).1, "Read 1 file, searched code 1 time, and performed 1 other action");
    assert_eq!(summary(&[done("TodoWrite"), done("Task"), done("Task")]).1, "Updated the plan and ran 2 agents");
    assert_eq!(summary(&[done("mcp__notes__list")]), ("wrench", "Used 1 tool".to_owned()));
    // Thoughts alone; one without words does not count.
    assert_eq!(summary(&[think("x")]), ("brain", "Thought".to_owned()));
    assert_eq!(summary(&[think("x"), think(" "), think("y")]).1, "Thought (×2)");
}

#[test]
fn steps_name_files_from_where_the_agent_works() {
    let here = Some(Path::new("/home/ann/harbor"));
    let read = call("Read", "/home/ann/harbor/src/queue.ts");
    assert_eq!((lone_label(&read, here), super::live_label(&read, here)), ("Read src/queue.ts".to_owned(), "Read src/queue.ts".to_owned()));
    assert_eq!(super::label("Edit", "/home/ann/harbor/src/queue.ts", here), "src/queue.ts");
    assert_eq!(super::label("Read", "/etc/hosts", here), "Read /etc/hosts");
    // What was run stands there as it was run.
    assert_eq!(super::label("Bash", "ls /home/ann/harbor/src", here), "ls /home/ann/harbor/src");
}

#[test]
fn steps_read_as_what_was_done() {
    assert_eq!(label("Bash", "cargo test --lib"), "cargo test --lib");
    assert_eq!(label("Read", "src/queue.ts"), "Read src/queue.ts");
    assert_eq!(label("Edit", " src/math.ts "), "src/math.ts");
    assert_eq!(label("Grep", "drain"), "Searched drain");
    assert_eq!(label("WebFetch", "example.org"), "Looked up example.org");
    assert_eq!(label("Task", "check the tests"), "Ran an agent: check the tests");
    assert_eq!(label("TodoWrite", "anything"), "Updated the plan");
    // A tool this app has no words for keeps its name.
    assert_eq!(label("mcp__notes__list", "today"), "mcp__notes__list today");
    assert_eq!(label("mcp__notes__list", ""), "mcp__notes__list");
    assert_eq!(label("mcp__notes__list", r#"{"day":"today"}"#), "mcp__notes__list");
    assert_eq!(given(r#" {"day":"today","all":true} "#), "{\n  \"all\": true,\n  \"day\": \"today\"\n}");
    assert_eq!((given("{ npm test; }"), given("echo \u{202e}x\n")), ("{ npm test; }".to_owned(), "echo \\u{202e}x".to_owned()));
    // A long command is on one line, and that only begins it.
    assert_eq!(label("Bash", "cd rust &&\n  cargo test"), "cd rust && cargo test");
    assert_eq!(label("Bash", &"x".repeat(300)), format!("{}…", "x".repeat(160)));
    assert_eq!([label("Bash", ""), label("Read", ""), label("Edit", "")], ["Ran a command", "Read file", "Changed a file"]);
    // Alone, an edit reads as its summary would.
    assert_eq!(lone_label(&call("Edit", "src/math.ts"), None), "Changed 1 file");
    assert_eq!(lone_label(&call("Bash", "ls"), None), "ls");
}

#[test]
fn the_live_line_names_the_program_and_stays_in_the_present() {
    assert_eq!(live_label(&call("Bash", "npm test -- export")), "Running npm");
    assert_eq!(live_label(&call("Bash", "cd rust && RUSTFLAGS=-Dwarnings cargo test")), "Running cargo");
    assert_eq!(live_label(&call("Bash", "sudo /usr/bin/apt-get update | tee log")), "Running apt-get");
    assert_eq!(live_label(&call("Bash", r#""C:\Program Files\Git\bin\git.exe" status"#)), "Running git");
    assert_eq!(live_label(&call("Bash", "cd rust")), "Running cd");
    assert_eq!(live_label(&call("Bash", "# all of them\nset -e\ncd rust\nmake all")), "Running make");
    for shell in ["for x in a b; do npm test; done", "cd rust && if [ -f a ]; then make; fi", "(cd rust; make)", "$tools = 5; make"] {
        assert_eq!(live_label(&call("Bash", shell)), "Running command", "{shell}");
    }
    assert_eq!(live_label(&call("Bash", "$HOME/.bun/bin/bun test")), "Running bun");
    assert_eq!(live_label(&done("Bash")), "Running command");
    assert_eq!(live_label(&call("Read", "src/a.rs")), "Read src/a.rs");
    assert_eq!(live_label(&think("  The queue\n drains twice. ")), "The queue drains twice.");
    assert_eq!(live_label(&think(" \n")), "Thinking");
}

#[test]
fn a_thought_shows_its_own_words() {
    assert_eq!(thought_label("  The queue\n drains twice. ", "Thought"), "The queue drains twice.");
    assert_eq!(thought_label(" \n", "Thinking"), "Thinking");
    // Codex puts a title in bold over each of its thoughts.
    let thought = "**Planning the _first_ step**\n\nI look at `a_b.rs` and 2 * 3 * 4.\n\n- one\n- two\n\n> three";
    assert_eq!(thought_label(thought, "Thought"), "Planning the first step I look at a_b.rs and 2 * 3 * 4. one two three");
    assert!(thought_label(&"\u{e9}".repeat(5000), "Thought").len() <= 600);
}
