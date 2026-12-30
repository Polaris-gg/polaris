use super::tabs::*;
use super::*;

#[test]
fn the_strip_moves_as_little_as_it_takes_to_show_a_tab() {
    assert_eq!(nearest(0.0, 200.0, (50.0, 150.0)), None, "it is in sight");
    assert_eq!(nearest(0.0, 200.0, (180.0, 280.0)), Some(80.0), "until its end shows");
    assert_eq!(nearest(80.0, 200.0, (0.0, 60.0)), Some(0.0), "back until its start shows");
    assert_eq!(nearest(0.0, 100.0, (300.0, 460.0)), Some(300.0), "of one that is wider than the strip the start");
}

#[test]
fn a_folder_of_repositories_is_told_from_an_empty_one() {
    let dir = std::env::temp_dir().join(format!("polaris-facts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("notes")).unwrap();
    let bare = read_facts(dir.clone(), true);
    assert!(!bare.repo && bare.inside.is_empty() && bare.dir == dir);
    let deeper = PathBuf::from("shore").join("buoy");
    for repo in [Path::new("anchor"), &deeper] {
        std::fs::create_dir_all(dir.join(repo).join(".git")).unwrap();
    }
    let several = read_facts(dir.clone(), true);
    assert!(!several.repo);
    assert_eq!(several.inside, ["anchor".to_owned(), deeper.display().to_string()]);
    assert!(read_facts(dir.clone(), false).inside.is_empty(), "nobody looks through a whole home folder");
    let one = read_facts(dir.join("anchor"), true);
    assert!(one.repo && one.inside.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn token_counts_read_short() {
    assert_eq!(tokens_short(950), "950");
    assert_eq!(tokens_short(41_234), "41.2k");
    assert_eq!(tokens_short(200_000), "200k");
    assert_eq!(tokens_short(1_000_000), "1M");
}

#[test]
fn paths_split_and_chain() {
    assert_eq!(split_path("src/app/main.rs"), ("main.rs", "src/app"));
    assert_eq!(split_path("README.md"), ("README.md", ""));
    let root = std::path::Path::new("/p");
    assert_eq!(chain(root, std::path::Path::new("/p/a/b")), [PathBuf::from("/p/a"), PathBuf::from("/p/a/b")]);
    assert!(chain(root, root).is_empty());
}

#[test]
fn the_panel_keeps_to_its_widths() {
    // The Electron app's own numbers: 540 until dragged, never under 360.
    assert_eq!(fitted_width(0.0, 1920.0, 1658.0, CHAT_MIN), 540.0);
    assert_eq!(fitted_width(200.0, 1920.0, 1658.0, CHAT_MIN), 360.0);
    // 70 % of the window at the most.
    assert_eq!(fitted_width(5000.0, 1920.0, 1658.0, CHAT_MIN), 1298.0);
    // The chat beside it keeps 360: in a 1100 px window the row is 838 and the panel 478.
    assert_eq!(fitted_width(0.0, 1100.0, 838.0, CHAT_MIN), 478.0);
    // A window too small for both leaves the panel its least width.
    assert_eq!(fitted_width(0.0, 900.0, 638.0, CHAT_MIN), 360.0);
    // Two threads keep that each, and the line between them.
    assert_eq!(fitted_width(0.0, 1366.0, 1104.0, 721.0), 383.0);
}

#[test]
fn closing_a_tab_shows_its_neighbor() {
    use Surface::*;
    let mut tabs = vec![Files, Git, Agents];
    assert_eq!(close_tab(&mut tabs, Some(Git), Git), Some(Agents), "the tab that took its place");
    assert_eq!(tabs, [Files, Agents]);
    assert_eq!(close_tab(&mut tabs, Some(Agents), Agents), Some(Files), "the one before the last");
    assert_eq!(close_tab(&mut tabs, Some(Files), Context), Some(Files), "a tab that is not open changes nothing");
    assert_eq!(close_tab(&mut tabs, Some(Files), Files), None);
    assert!(tabs.is_empty());
    let mut tabs = vec![Files, Git];
    assert_eq!(close_tab(&mut tabs, Some(Files), Git), Some(Files), "closing another tab keeps the one in view");
}

#[test]
fn tabs_can_show_under_each_other() {
    use Surface::*;
    let mut p = Panel::default();
    assert!(p.shown().is_empty());
    p.open(Files);
    p.open(Git);
    assert_eq!(p.shown(), [Git], "one at a time until asked");
    p.open_under(Context);
    assert_eq!((p.shown(), p.active), (vec![Git, Context], Some(Context)));
    assert_eq!(p.tabs, [Files, Git, Context]);
    p.open(Files);
    assert_eq!(p.shown(), [Git, Context, Files], "a tab opened now joins them");
    p.open(Git);
    assert_eq!((p.shown().len(), p.active), (3, Some(Git)), "one in sight already stays where it is");
    p.hide(Git);
    assert_eq!((p.shown(), p.active), (vec![Context, Files], Some(Context)));
    assert_eq!(p.tabs.len(), 3, "its tab stays");
    p.close(Context);
    assert_eq!((p.shown(), p.stacked()), (vec![Files], false));
    assert_eq!(p.tabs, [Files, Git]);
    p.toggle_stack();
    assert_eq!(p.shown(), [Files, Git]);
    p.show_alone(Git);
    assert_eq!(p.shown(), [Git]);
    p.close(Git);
    p.close(Files);
    assert!(p.shown().is_empty() && p.tabs.is_empty());
}

#[test]
fn a_dragged_surface_moves_in_the_tabs_and_in_the_stack() {
    use Surface::*;
    let mut p = Panel { tabs: vec![Files, Git, Context], active: Some(Git), ..Default::default() };
    p.move_past(Files, Git, true);
    assert_eq!((p.tabs.clone(), p.active, p.stacked()), (vec![Git, Files, Context], Some(Git), false));
    p.toggle_stack();
    p.move_past(Context, Git, false);
    assert_eq!((p.shown(), p.active), (vec![Context, Git, Files], Some(Git)));
    assert_eq!(p.tabs, [Context, Git, Files], "both keep the same order");
    // A tab that is not in sight moves among the tabs only.
    p.hide(Files);
    p.move_past(Files, Context, false);
    assert_eq!((p.tabs.clone(), p.shown()), (vec![Files, Context, Git], vec![Context, Git]));
    // Opened in another order, they end on the side they were dragged to.
    p.stack = vec![Git, Context];
    p.move_past(Context, Git, true);
    assert_eq!((p.tabs.clone(), p.shown()), (vec![Files, Git, Context], vec![Git, Context]));
}

#[test]
fn every_surface_has_its_own_key_and_letter() {
    for s in Surface::ALL {
        assert_eq!(Surface::from_key(s.key()), Some(s));
        assert_eq!(Surface::for_letter(&s.letter().to_string()), Some(s));
        assert_eq!(Surface::for_letter(&s.letter().to_ascii_lowercase().to_string()), Some(s));
    }
    let letters: HashSet<char> = Surface::ALL.iter().map(|s| s.letter()).collect();
    assert_eq!(letters.len(), Surface::ALL.len());
    assert_eq!(Surface::for_letter("x"), None);
    assert_eq!(Surface::for_letter("fg"), None, "one key at a time");
    assert_eq!(Surface::from_key("overview"), None);
    // A subagent's tab is opened from the chat only: the launcher does not list it, and a
    // layout that was kept does not bring it back.
    assert!(!Surface::ALL.contains(&Surface::Subagent));
    assert_eq!(Surface::from_key(Surface::Subagent.key()), None);
    assert_eq!(Surface::for_letter(&Surface::Subagent.letter().to_string()), None);
    // Neither is a file's, which is kept with its file.
    assert_eq!((Surface::from_key(Surface::File(1).key()), Surface::for_letter(&Surface::File(1).letter().to_string())), (None, None));
    // A new terminal and a new page have their letters; an open one ends with Polaris, so it is
    // not kept.
    assert_eq!([Surface::for_letter("t"), Surface::for_letter("b")], [Some(Surface::Terminal(0)), Some(Surface::Browser(0))]);
    assert_eq!([Surface::Terminal(0), Surface::Browser(0)].map(|s| Surface::from_key(s.key())), [None; 2]);
    // The test windows are listed, on Linux, and not kept either.
    assert_eq!(Surface::for_letter("w"), cfg!(target_os = "linux").then_some(Surface::Tests));
    assert!([Surface::Terminal(0), Surface::Browser(0), Surface::Tests].iter().all(|s| !letters.contains(&s.letter())));
    assert_eq!(Surface::from_key(Surface::Tests.key()), None);
}
