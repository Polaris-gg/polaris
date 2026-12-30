use super::*;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("polaris-test-{name}-{}", new_id("x")));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Builds up to 0.1 saved the folders of projects on Windows as `\\?\C:\work`.
#[test]
fn folders_are_kept_in_the_short_form() {
    let dir = tmp("short");
    let long = |path: &str| PathBuf::from(format!(r"\\?\{path}"));
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let id = s.add_project(&dir).unwrap();
    assert!(!s.state.projects[0].path.to_string_lossy().starts_with(r"\\?\"));
    let t = s.add_thread(&id, ProviderKind::Claude).unwrap();
    s.state.projects[0].path = long(r"C:\work\harbor");
    s.thread_mut(&t).unwrap().worktree = Some(WorktreeRef { path: long(r"C:\trees\one"), branch: "b".into(), base: None });
    s.state.layout.open_dirs = vec![long(r"C:\work\harbor\src")];
    s.state.layout.panel_files = vec![crate::model::PanelFile { dir: long(r"C:\work\harbor"), path: long(r"C:\work\harbor\a.rs") }];
    s.save_now().unwrap();
    let s = Store::open(dir.join("s.json")).unwrap().state;
    assert_eq!(s.projects[0].path, Path::new(r"C:\work\harbor"));
    assert_eq!(s.threads[0].worktree.as_ref().unwrap().path, Path::new(r"C:\trees\one"));
    assert_eq!(s.layout.open_dirs, [Path::new(r"C:\work\harbor\src")]);
    assert_eq!((&*s.layout.panel_files[0].dir, &*s.layout.panel_files[0].path), (Path::new(r"C:\work\harbor"), Path::new(r"C:\work\harbor\a.rs")));
}

#[test]
fn hide_delete_and_persist() {
    let dir = tmp("store");
    let proj = tmp("proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let id = s.add_project(&proj).unwrap();
    let t = s.add_thread(&id, ProviderKind::Claude).unwrap();
    assert_eq!(s.add_project(&proj).unwrap(), id, "same path is not duplicated");

    s.set_hidden(&id, true).unwrap();
    let s2 = Store::open(dir.join("s.json")).unwrap();
    assert!(s2.state.projects[0].hidden);
    assert_eq!(s2.state.threads.len(), 1);

    // Adding a hidden project again brings it back.
    s.add_project(&proj).unwrap();
    assert!(!s.state.projects[0].hidden);

    s.delete_project(&id).unwrap();
    assert!(s.state.projects.is_empty() && s.state.threads.is_empty());
    assert!(s.thread_mut(&t).is_none());
    assert!(proj.exists(), "deleting never touches the folder");
}

#[test]
fn a_thread_forks_at_the_end_of_a_turn() {
    let dir = tmp("fork");
    let proj = tmp("fork-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let src = s.add_thread(&p, ProviderKind::Codex).unwrap();
    let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
    let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
    {
        let t = s.thread_mut(&src).unwrap();
        t.title = "Login form".into();
        (t.model, t.effort, t.session_id) = (Some("gpt-5.4".into()), Some("high".into()), Some("sess-1".into()));
        *t.messages = vec![user("fix it"), reply("fixed"), Message::Worked { secs: 3, stopped: false }, user("and the test"), reply("done")];
    }
    let fork = s.fork_thread(&src, 1).unwrap();
    let source = s.state.threads.iter().find(|t| t.id == src).unwrap().clone();
    let t = s.state.threads.iter().find(|t| t.id == fork).unwrap().clone();
    let json = |m: &[Message]| serde_json::to_string(m).unwrap();
    assert_eq!(json(&t.messages), json(&source.messages[..3]), "the first turn, its Worked line included");
    assert_eq!((t.title.as_str(), t.project_id.as_str(), t.provider), ("Login form fork", p.as_str(), ProviderKind::Codex));
    assert_eq!((t.model.as_deref(), t.effort.as_deref()), (Some("gpt-5.4"), Some("high")), "same model and reasoning");
    assert_eq!(t.fork, Some(Fork { from: src.clone(), at: 3, detached: false }));
    assert_eq!(t.session_id, None, "a session of its own");
    assert!(t.seed.as_deref().is_some_and(|c| c.contains("User: fix it") && c.contains("Assistant: fixed") && !c.contains("and the test")), "told what came along, no more");
    assert_eq!(source.messages.len(), 5, "the source is left as it was");
    // Kept across a restart, and a thread that never forked writes nothing about it.
    let again = Store::open(dir.join("s.json")).unwrap();
    assert_eq!(again.state.threads.iter().find(|t| t.id == fork).unwrap().fork, Some(Fork { from: src.clone(), at: 3, detached: false }));
    s.save_now().unwrap();
    let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
    assert_eq!(raw.matches("\"fork\"").count(), 1, "only the fork has the field");
    assert!(s.fork_thread("thread-gone", 0).is_err());
}

#[test]
fn a_fork_takes_along_the_plans_proposed_up_to_there() {
    let dir = tmp("fork-plans");
    let proj = tmp("fork-plans-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let src = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
    let step = |id: &str| Message::Tool { id: id.into(), name: "ExitPlanMode".into(), summary: String::new(), output: Some(String::new()), is_error: false };
    {
        let t = s.thread_mut(&src).unwrap();
        *t.messages = vec![user("plan it"), step("a"), Message::Worked { secs: 2, stopped: false }, user("again"), step("b")];
        t.propose("a", "# First".into());
        t.propose("b", "# Second".into());
    }
    s.save().unwrap();
    let fork = s.fork_thread(&src, 1).unwrap();
    let t = s.state.threads.iter().find(|t| t.id == fork).unwrap();
    // The second plan stayed behind, so the first one waits for an answer again.
    assert_eq!(t.plans, [Plan { id: "a".into(), markdown: "# First".into(), status: PlanStatus::Active, unfinished: false }]);
    // Saved with the thread, and read back.
    let again = Store::open(dir.join("s.json")).unwrap();
    let source = again.state.threads.iter().find(|t| t.id == src).unwrap();
    assert_eq!(source.plans.iter().map(|p| (p.id.as_str(), p.status)).collect::<Vec<_>>(), [("a", PlanStatus::Superseded), ("b", PlanStatus::Active)]);
    assert_eq!(source.open_plan().map(|p| p.markdown.as_str()), Some("# Second"));
}

#[test]
fn a_thread_goes_back_to_before_a_prompt() {
    let dir = tmp("rewind");
    let proj = tmp("rewind-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let id = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let user = |text: &str, at: u64, steer: bool| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer };
    let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
    let step = |id: &str, name: &str| Message::Tool { id: id.into(), name: name.into(), summary: String::new(), output: None, is_error: false };
    let file = crate::attachment::Attachment { path: proj.join("shot.png"), name: "shot.png".into(), mime: "image/png".into(), bytes: 0 };
    let sub = |id: &str| -> Subagent { serde_json::from_value(serde_json::json!({ "id": id, "title": "Look around" })).unwrap() };
    {
        let t = s.thread_mut(&id).unwrap();
        t.session_id = Some("sess-1".into());
        t.unread = true;
        *t.messages = vec![
            user("fix the form", 100, false),
            step("s1", "Task"),
            step("p1", "ExitPlanMode"),
            reply("Here is the plan."),
            Message::Worked { secs: 3, stopped: false },
            Message::User { text: "carry it out".into(), attachments: vec![file.clone()], at: Some(200), steer: false },
            step("s2", "Task"),
            user("and faster", 250, true),
            reply("Done."),
            user("now the tests", 300, false),
            reply("Tests pass."),
        ];
        // Then the agent went on by itself.
        let notice = crate::background::notice(&t.messages, &[], 360);
        t.messages.push(notice);
        t.subagents = vec![sub("s1"), sub("s2")];
        // Two steps left a question open, one in each of the first two turns.
        t.open_questions = ["s1", "s2"].map(|id| crate::questions::Open { id: id.into(), questions: vec![] }).into();
        t.propose("p1", "# Plan".into());
        t.carried_out("p1");
    }
    // Two forks of it: one made after the first turn, one after the second.
    let early = s.fork_thread(&id, 3).unwrap();
    let late = s.fork_thread(&id, 8).unwrap();
    let fork_of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().fork.clone().unwrap();
    assert_eq!((fork_of(&s, &early).at, fork_of(&s, &late).at), (5, 9));
    assert!(s.state.threads.iter().all(|t| t.id == id || t.open_questions.is_empty()), "a question is answered where it was put");

    // Only a prompt that began a turn can be gone back to.
    for at in [3, 7, 11, 99] {
        assert_eq!(s.rewind_thread(&id, at, true).unwrap_err().to_string(), "The message to rewind is no longer available.");
    }
    assert!(s.rewind_thread("thread-gone", 0, true).is_err());

    let back = s.rewind_thread(&id, 5, true).unwrap();
    assert_eq!((back.text.as_str(), back.attachments.len(), back.at), ("carry it out", 1, Some(200)), "the prompt returns with its files");
    assert_eq!(back.sent, [200, 300, 360], "when the turns began that are gone; the prompt that steered began none");
    let t = s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
    assert_eq!(t.messages.len(), 5);
    assert_eq!((t.session_id.as_deref(), t.unread), (None, false), "a session of its own again");
    let seed = t.seed.clone().unwrap();
    assert!(seed.starts_with("This chat went back to an earlier point:") && seed.contains("The files were left as they are now"), "{seed}");
    assert!(seed.contains("User: fix the form") && seed.contains("Here is the plan.") && !seed.contains("carry it out") && !seed.contains("Tests pass"), "{seed}");
    assert_eq!(t.subagents.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["s1"], "the subagents of the turns that are gone went with them");
    assert_eq!(t.open_questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["s1"], "and so did their questions");
    assert_eq!(t.plans.iter().map(|p| p.status).collect::<Vec<_>>(), [PlanStatus::Active], "the plan waits for the user's word again");
    // The fork made before that point keeps its mark here; the later one has none any more.
    assert_eq!((fork_of(&s, &early).detached, fork_of(&s, &late).detached), (false, true));
    // Saved, and a thread that never went back writes nothing new.
    s.save_now().unwrap();
    let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
    assert_eq!((raw.matches("\"detached\"").count(), raw.matches("\"base\"").count()), (1, 0));

    // With the files put back the agent is not warned of them. A chat that began with a
    // summary is told it again, also when nothing of the chat itself is left.
    s.thread_mut(&id).unwrap().base = Some("Context from an earlier chat.".into());
    s.thread_mut(&id).unwrap().messages.push(user("again", 400, false));
    assert_eq!(s.rewind_thread(&id, 5, false).unwrap().sent, [400]);
    let seed = s.state.threads.iter().find(|t| t.id == id).unwrap().seed.clone().unwrap();
    assert!(seed.starts_with("Context from an earlier chat.\n---\nThis chat went back") && !seed.contains("The files were left"), "{seed}");
    assert_eq!(s.rewind_thread(&id, 0, true).unwrap().text, "fix the form");
    let t = s.state.threads.iter().find(|t| t.id == id).unwrap();
    assert_eq!((t.messages.len(), t.seed.as_deref(), t.plans.len(), t.subagents.len()), (0, Some("Context from an earlier chat."), 0, 0));
    assert!(fork_of(&s, &early).detached, "and the first fork's point is gone now too");

    // A fork that goes back to before the point it was made at begins where it now ends.
    let end = s.state.threads.iter().find(|t| t.id == late).unwrap().messages.len();
    assert_eq!(end, 9);
    s.rewind_thread(&late, 5, true).unwrap();
    assert_eq!(fork_of(&s, &late).at, 5);
}

#[test]
fn a_fork_is_merged_back_into_the_thread_it_came_from() {
    let dir = tmp("merge");
    let proj = tmp("merge-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let src = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
    let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
    let of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
    *s.thread_mut(&src).unwrap().messages = vec![user("fix it", 1), reply("fixed"), user("and the test", 2), reply("done")];
    s.thread_mut(&src).unwrap().model = Some("claude-opus-5-6".into());
    let fork = s.fork_thread(&src, 1).unwrap();
    assert_eq!(s.merge_back(&fork, false).unwrap_err().to_string(), crate::lineage::NO_RUN, "nothing was said in it yet");
    assert!(s.merge_back(&src, false).is_err(), "it is no fork");
    s.thread_mut(&fork).unwrap().messages.extend([user("with dayjs", 3), reply("dayjs is in")]);
    s.thread_mut(&fork).unwrap().model = Some("claude-haiku-5-5".into());
    assert!(s.merge_back(&fork, true).is_err(), "a turn runs in it");

    assert_eq!(s.merge_back(&fork, false).unwrap(), src);
    let t = of(&s, &src);
    assert_eq!((t.messages.len(), t.handoffs.len()), (4, 1), "nothing is added to what was said there");
    let h = &t.handoffs[0];
    assert_eq!((h.from.as_deref(), h.at, h.upto, h.heard), (Some(fork.as_str()), 4, 4, false));
    assert_eq!((h.by.model.as_deref(), h.to.model.as_deref()), (Some("claude-haiku-5-5"), Some("claude-opus-5-6")));
    assert!(h.text.contains("User: with dayjs") && h.text.contains("Assistant: dayjs is in") && !h.text.contains("fix it") && !h.text.contains("another folder"), "{}", h.text);
    assert_eq!(s.merge_back(&fork, false).unwrap_err().to_string(), crate::lineage::ALL_MERGED);

    // More of it before the next prompt: one handoff with both. After it, the new part alone.
    s.thread_mut(&fork).unwrap().messages.extend([user("faster", 4), reply("it is")]);
    s.merge_back(&fork, false).unwrap();
    let t = of(&s, &src);
    assert!(t.handoffs.len() == 1 && t.handoffs[0].text.contains("with dayjs") && t.handoffs[0].text.contains("faster"));
    s.thread_mut(&src).unwrap().messages.extend([user("take that", 5), reply("taken")]);
    crate::lineage::heard(s.thread_mut(&src).unwrap());
    s.thread_mut(&fork).unwrap().messages.extend([user("smaller", 6), reply("that too")]);
    // It has a checkout of its own by now.
    s.thread_mut(&fork).unwrap().worktree = Some(WorktreeRef { path: proj.join("tree"), branch: "dayjs".into(), base: None });
    s.merge_back(&fork, false).unwrap();
    let t = of(&s, &src);
    assert_eq!(t.handoffs.iter().map(|h| (h.at, h.upto, h.heard)).collect::<Vec<_>>(), [(4, 6, true), (6, 8, false)]);
    assert!(t.handoffs[1].text.contains("smaller") && !t.handoffs[1].text.contains("faster") && t.handoffs[1].text.contains("another folder"), "{}", t.handoffs[1].text);

    // A fork made after the merge knows of it. One made before it does not.
    let (late, early) = (s.fork_thread(&src, 5).unwrap(), s.fork_thread(&src, 1).unwrap());
    assert_eq!(of(&s, &late).handoffs.iter().map(|h| (h.at, h.heard)).collect::<Vec<_>>(), [(4, false)]);
    assert!(of(&s, &early).handoffs.is_empty());

    // The fork goes back: what is said in it from there on is new again.
    s.rewind_thread(&fork, 6, true).unwrap();
    assert_eq!(of(&s, &src).handoffs.iter().map(|h| h.upto).collect::<Vec<_>>(), [6, 6]);
    // The thread itself goes back to before the prompt that told of the first merge: that
    // one is told again, the later one is gone with what it stood after.
    s.rewind_thread(&src, 4, true).unwrap();
    assert_eq!(of(&s, &src).handoffs.iter().map(|h| (h.at, h.heard)).collect::<Vec<_>>(), [(4, false)]);
    s.rewind_thread(&src, 2, true).unwrap();
    assert!(of(&s, &src).handoffs.is_empty());
    // Kept across a restart, and a thread without one writes nothing about it.
    s.save_now().unwrap();
    let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
    assert_eq!(raw.matches("\"handoffs\"").count(), 1, "only the late fork has the field");
    s.merge_back(&fork, false).unwrap();
    assert_eq!(of(&Store::open(dir.join("s.json")).unwrap(), &src).handoffs, of(&s, &src).handoffs);
}

#[test]
fn a_thread_that_changed_hands_forks_and_goes_back() {
    use crate::{lineage::heard, takeover};
    let dir = tmp("hands");
    let proj = tmp("hands-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let id = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
    let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
    let of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
    let t = s.thread_mut(&id).unwrap();
    let claude = Who::of(t);
    (t.messages, t.session_id) = (vec![user("fix it", 1), reply("fixed")].into(), Some("c1".into()));
    takeover::give(t, Who { provider: ProviderKind::Codex, model: None }, false);
    takeover::take_over(t);
    t.messages.push(user("and the test", 2));
    (t.session_id, t.seed) = (Some("x1".into()), None);
    heard(t);
    t.messages.push(reply("done"));

    // A fork is told all of it once, whoever said it, and has no session of either agent.
    let fork = s.fork_thread(&id, 3).unwrap();
    let t = of(&s, &fork);
    assert_eq!((t.provider, t.session_id.as_deref(), t.parts.len(), t.handoffs.len(), takeover::given(&t)), (ProviderKind::Codex, None, 0, 1, false));
    assert!(t.seed.as_deref().is_some_and(|s| s.contains("fix it") && s.contains("and the test")));

    // Back to the prompt that went to Codex: Codex begins anew, Claude would just go on.
    s.rewind_thread(&id, 2, false).unwrap();
    let t = of(&s, &id);
    assert_eq!((t.provider, t.session_id.as_deref(), t.parts.len()), (ProviderKind::Codex, None, 1));
    assert_eq!(t.handoffs.iter().map(|h| (h.at, h.heard)).collect::<Vec<_>>(), [(2, true)]);
    assert!(t.seed.as_deref().is_some_and(|s| s.contains("fix it") && !s.contains("and the test")));
    assert_eq!(t.back, None, "the turn it goes back to was Claude's");
    takeover::give(s.thread_mut(&id).unwrap(), claude, false);
    let t = of(&s, &id);
    assert_eq!((t.session_id.as_deref(), t.seed.as_deref(), t.handoffs.len(), t.parts.len()), (Some("c1"), None, 0, 0));
}

#[test]
fn a_thread_goes_on_in_a_copy_of_its_agents_session() {
    use crate::marks::{Back, Mark, Point, next};
    let dir = tmp("marks");
    let proj = tmp("marks-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let id = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let user = |text: &str, at: u64| Message::User { text: text.into(), attachments: vec![], at: Some(at), steer: false };
    let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
    let changes = |paths: &[&str]| Message::Changes { files: paths.iter().map(|p| FileChange { path: (*p).into(), added: 1, removed: 0 }).collect() };
    let mark = |at: usize, last: &str| Mark { at, provider: ProviderKind::Claude, point: Point { session: "c1".into(), last: last.into() } };
    let of = |s: &Store, id: &str| s.state.threads.iter().find(|t| t.id == id).unwrap().clone();
    let t = s.thread_mut(&id).unwrap();
    t.session_id = Some("c1".into());
    *t.messages = vec![user("look at it", 1), reply("I did"), changes(&[]), user("fix it", 2), reply("fixed"), changes(&["a.rs"]), user("thanks", 3), reply("sure")];
    t.marks = vec![mark(0, "a"), mark(3, "b"), mark(6, "c")];

    // A fork goes on where the turn it was made at ended. It knows the files as they were
    // then, and is told if they changed since.
    let forks = [1, 4, 7].map(|at| s.fork_thread(&id, at).unwrap());
    let [first, second, last] = [0, 1, 2].map(|k| of(&s, &forks[k]));
    assert_eq!(first.back, Some(Back { to: mark(0, "a"), files_kept: true }));
    assert_eq!((second.back.clone(), second.marks.len()), (Some(Back { to: mark(3, "b"), files_kept: false }), 2));
    assert_eq!(last.back, Some(Back { to: mark(6, "c"), files_kept: false }));
    assert!(forks.iter().all(|f| of(&s, f).session_id.is_none()), "the session itself is the other thread's");
    let out = next(&first);
    assert_eq!((out.from, out.untold.as_deref()), (Some(mark(0, "a").point), Some(crate::context::FILES_KEPT)));
    assert!(out.anew.unwrap().contains("look at it"), "should it be gone, the talk is told in words");
    // So does a fork of a fork that said nothing yet.
    let again = s.fork_thread(&forks[1], 1).unwrap();
    assert_eq!(of(&s, &again).back, Some(Back { to: mark(0, "a"), files_kept: true }));

    // Back to an earlier prompt, with the files as they are, and with them put back.
    s.rewind_thread(&id, 6, true).unwrap();
    let t = of(&s, &id);
    assert_eq!((t.session_id.as_ref(), &t.back), (None, &Some(Back { to: mark(3, "b"), files_kept: true })));
    assert_eq!(Store::open(dir.join("s.json")).map(|s| of(&s, &id)).unwrap().back, t.back, "kept across a restart");
    s.rewind_thread(&id, 3, false).unwrap();
    let t = of(&s, &id);
    assert_eq!((&t.back, &t.marks), (&Some(Back { to: mark(0, "a"), files_kept: false }), &vec![mark(0, "a")]));
    // Before the first prompt there is nothing to go on from.
    s.rewind_thread(&id, 0, false).unwrap();
    let t = of(&s, &id);
    assert_eq!((t.back, t.marks.len(), t.seed), (None, 0, None));

    // A turn that nobody marked: the talk is told in words, as an earlier version did it.
    let t = s.thread_mut(&id).unwrap();
    (t.messages, t.session_id) = (vec![user("look at it", 1), reply("I did"), user("fix it", 2)].into(), Some("c1".into()));
    s.rewind_thread(&id, 2, true).unwrap();
    assert!(of(&s, &id).back.is_none() && of(&s, &id).seed.is_some());
    s.save_now().unwrap();
    let raw = std::fs::read_to_string(dir.join("s.json")).unwrap();
    assert_eq!((raw.matches("\"marks\"").count(), raw.matches("\"back\"").count()), (4, 4), "the forks alone write of it");
}

#[test]
fn projects_move_into_the_projects_folder() {
    let dir = tmp("move");
    let work = tmp("move-work");
    let root = tmp("move-root");
    std::fs::create_dir_all(work.join("app/inner")).unwrap();
    std::fs::write(work.join("app/inner/f.txt"), "x").unwrap();
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let app = s.add_project(&work.join("app")).unwrap();
    let inner = s.add_project(&work.join("app/inner")).unwrap();
    let t = s.add_thread(&app, ProviderKind::Claude).unwrap();
    let wt = work.join("app/.wt");
    s.thread_mut(&t).unwrap().worktree = Some(WorktreeRef { path: wt, branch: "b".into(), base: None });
    let dest = s.move_project_into(&app, &root).unwrap();
    let root = platform::real_path(&root).unwrap();
    assert_eq!(dest, root.join("app-#1"));
    assert!(dest.join("inner/f.txt").exists() && !work.join("app").exists());
    let path = |id: &str| s.state.projects.iter().find(|p| p.id == id).unwrap().path.clone();
    assert_eq!((path(&app), path(&inner)), (dest.clone(), dest.join("inner")));
    assert_eq!(s.state.projects.iter().find(|p| p.id == app).unwrap().name, "app-#1");
    assert_eq!(s.thread_mut(&t).unwrap().worktree.as_ref().unwrap().path, dest.join(".wt"));
    assert!(s.move_project_into(&app, &root).is_err(), "already there");
    assert_eq!(Store::open(dir.join("s.json")).unwrap().state.projects[0].path, dest, "saved");
}

#[test]
fn a_place_is_found_under_another_spelling() {
    let dir = tmp("real");
    std::fs::create_dir_all(dir.join("a/b")).unwrap();
    let b = platform::real_path(&dir.join("a/b")).unwrap();
    // The parts that are gone are attached as written.
    assert_eq!(real(&dir.join("a/b/gone/file.txt")), b.join("gone").join("file.txt"));
    assert_eq!(real(&dir.join("a").join("..").join("a").join("b")), b);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("a"), dir.join("link")).unwrap();
        assert_eq!(real(&dir.join("link/b/gone")), b.join("gone"), "through a link");
    }
}

#[cfg(unix)]
#[test]
fn a_move_follows_a_path_saved_through_a_link() {
    let dir = tmp("move-link");
    let root = tmp("move-link-root");
    std::fs::create_dir_all(dir.join("work/app")).unwrap();
    std::os::unix::fs::symlink(dir.join("work"), dir.join("link")).unwrap();
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let app = s.add_project(&dir.join("work/app")).unwrap();
    let t = s.add_thread(&app, ProviderKind::Claude).unwrap();
    s.thread_mut(&t).unwrap().worktree = Some(WorktreeRef { path: dir.join("link/app/.wt"), branch: "b".into(), base: None });
    let dest = s.move_project_into(&app, &root).unwrap();
    assert_eq!(s.thread_mut(&t).unwrap().worktree.as_ref().unwrap().path, dest.join(".wt"));
}

#[test]
fn wiping_keeps_projects_only_when_asked_and_only_touches_polaris_files() {
    let dir = tmp("wipe");
    let proj = tmp("wipe-proj");
    std::fs::write(proj.join("code.rs"), "x").unwrap();
    for d in ["attachments", "fonts", "worktrees", "source", "snapshots", "link", "browser"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    for f in ["model-prices.json", "commands.json", "banner-1.png", "background.jpg", "star.preferences", "notes.txt"] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let mut s = Store::open(dir.join("rust-state.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    s.add_thread(&p, ProviderKind::Claude).unwrap();
    s.state.settings.calm = true;
    crate::browser::remember(&mut s.state.projects[0].pages, "http://localhost:3000/", "Mine", 1);
    s.save().unwrap();

    s.wipe(true).unwrap();
    let after = Store::open(dir.join("rust-state.json")).unwrap();
    assert_eq!((after.state.projects.len(), after.state.threads.len(), after.state.settings.calm), (1, 1, false));
    assert!(after.state.projects[0].pages.is_empty());
    assert!(dir.join("attachments").exists() && dir.join("worktrees").exists());
    for gone in ["fonts", "source", "snapshots", "link", "browser", "model-prices.json", "commands.json", "banner-1.png", "background.jpg", "star.preferences"] {
        assert!(!dir.join(gone).exists(), "{gone} stays");
    }

    s.wipe(false).unwrap();
    let after = Store::open(dir.join("rust-state.json")).unwrap();
    assert!(after.state.projects.is_empty() && after.state.threads.is_empty());
    assert!(!dir.join("attachments").exists() && !dir.join("worktrees").exists());
    assert!(dir.join("notes.txt").exists(), "files that are not Polaris's stay");
    assert!(proj.join("code.rs").exists(), "project folders are never touched");
}

#[test]
fn agents_join_a_thread() {
    let dir = tmp("crew");
    let proj = tmp("crew-proj");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let lead = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let other = s.add_thread(&p, ProviderKind::Claude).unwrap();
    let checkout = crate::model::WorktreeRef { path: proj.join("checkout"), branch: "feature".into(), base: None };
    s.thread_mut(&lead).unwrap().worktree = Some(checkout.clone());
    let a = s.add_agent(&lead, ProviderKind::Codex).unwrap();
    // Adding from an added agent joins the same lead, not a chain.
    let b = s.add_agent(&a, ProviderKind::OpenCode).unwrap();
    assert_eq!(s.thread_mut(&b).unwrap().worktree.as_ref(), Some(&checkout));
    let ids = |s: &Store, id: &str| s.state.crew(id).iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&s, &lead), [lead.clone(), a.clone(), b.clone()]);
    assert_eq!(ids(&s, &b), ids(&s, &lead), "any agent finds the whole crew");
    assert_eq!(s.state.lead_of(&b), lead);
    assert_eq!(ids(&s, &other), vec![other.clone()]);
    let reopened = Store::open(dir.join("s.json")).unwrap();
    assert_eq!(ids(&reopened, &a), ids(&s, &lead), "kept in the state file");

    s.delete_thread(&a).unwrap();
    assert_eq!(ids(&s, &lead), [lead.clone(), b.clone()], "removing one agent keeps the others");
    s.delete_thread(&lead).unwrap();
    assert!(s.thread_mut(&b).is_none(), "deleting the thread deletes its agents");
    assert!(s.thread_mut(&other).is_some());
}

#[test]
fn the_sandbox_knows_which_folders_are_isolated() {
    use crate::sandbox::is_isolated;
    let (dir, proj, tree) = (tmp("iso"), tmp("iso-proj"), tmp("iso-tree"));
    std::fs::create_dir(proj.join("sub")).unwrap();
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let p = s.add_project(&proj).unwrap();
    let t = s.add_thread(&p, ProviderKind::Claude).unwrap();
    s.thread_mut(&t).unwrap().worktree = Some(crate::model::WorktreeRef { path: tree.clone(), branch: "feature".into(), base: None });
    assert!(!is_isolated(&proj));
    s.set_sandbox(&p, true).unwrap();
    assert!(is_isolated(&proj) && is_isolated(&proj.join("sub")) && is_isolated(&tree));
    s.set_sandbox(&p, false).unwrap();
    assert!(!is_isolated(&proj) && !is_isolated(&tree));

    // Isolated, an agent there could still change everything you have.
    let computer = s.computer_project().unwrap();
    assert!(s.set_sandbox(&computer, true).is_err());
    assert!(!s.project_mut(&computer).unwrap().isolated);
}

#[test]
fn one_computer_project() {
    let dir = tmp("computer");
    let mut s = Store::open(dir.join("s.json")).unwrap();
    let a = s.computer_project().unwrap();
    assert_eq!(s.computer_project().unwrap(), a, "made once");
    let p = &s.state.projects[0];
    assert!(p.computer && p.name == "Computer" && p.remote.is_none());
    let s2 = Store::open(dir.join("s.json")).unwrap();
    assert!(s2.state.projects[0].computer, "kept in the state file");
}
