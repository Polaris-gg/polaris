//! A plan the agent proposes before it builds (the Electron app's `proposedPlan.ts`): its
//! title, what its card shows, the file it is saved as, and the message that asks the agent to
//! carry it out.

use crate::model::{Message, Plan, PlanStatus, ProviderKind, Thread};
use std::path::{Component, Path, PathBuf};

/// What a message that asks for a plan to be carried out begins with.
pub const IMPLEMENT_PREFIX: &str = "PLEASE IMPLEMENT THIS PLAN:\n";

/// A card folds a plan longer than this many characters, or than [`LONG_LINES`] lines.
const LONG_CHARS: usize = 900;
const LONG_LINES: usize = 20;

/// How many lines with words a folded card shows.
pub const PREVIEW_LINES: usize = 10;

/// The line opens a heading: up to three blanks, one to six `#`, a blank. What follows the
/// blank comes back.
fn heading_rest(line: &str) -> Option<&str> {
    let body = line.trim_start();
    if line.len() - body.len() > 3 {
        return None;
    }
    let rest = body.trim_start_matches('#');
    if !(1..=6).contains(&(body.len() - rest.len())) {
        return None;
    }
    let mut after = rest.chars();
    after.next().filter(|c| c.is_whitespace())?;
    Some(after.as_str())
}

/// What a heading line says.
fn heading(line: &str) -> Option<&str> {
    heading_rest(line).filter(|said| !said.is_empty()).map(str::trim)
}

/// The plan's title: what its first heading says.
pub fn title(markdown: &str) -> Option<String> {
    markdown.lines().find_map(heading).filter(|said| !said.is_empty()).map(str::to_owned)
}

/// The plan as its card shows it: without the heading that is its title, and without a
/// "Summary" heading over its first paragraph.
pub fn displayed(markdown: &str) -> String {
    let mut lines: Vec<&str> = markdown.trim_end().lines().collect();
    if lines.first().is_some_and(|l| heading_rest(l).is_some()) {
        lines.remove(0);
    }
    let drop_blank = |lines: &mut Vec<&str>| {
        while lines.first().is_some_and(|l| l.trim().is_empty()) {
            lines.remove(0);
        }
    };
    drop_blank(&mut lines);
    if lines.first().and_then(|l| heading(l)).is_some_and(|said| said.eq_ignore_ascii_case("summary")) {
        lines.remove(0);
        drop_blank(&mut lines);
    }
    lines.join("\n")
}

/// A long plan folds in its card.
pub fn folds(markdown: &str) -> bool {
    markdown.encode_utf16().count() > LONG_CHARS || markdown.split('\n').count() > LONG_LINES
}

/// What a folded card shows: the first `max_lines` lines that have words, then "..." when
/// there is more.
pub fn preview(markdown: &str, max_lines: usize) -> String {
    let shown = displayed(markdown);
    let mut lines: Vec<&str> = Vec::new();
    let (mut seen, mut more) = (0, false);
    for line in shown.trim_end().lines().map(str::trim_end) {
        let words = !line.trim().is_empty();
        if words && seen >= max_lines {
            more = true;
            break;
        }
        lines.push(line);
        seen += usize::from(words);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return title(markdown).unwrap_or_else(|| "Plan preview unavailable.".to_owned());
    }
    if more {
        lines.extend(["", "..."]);
    }
    lines.join("\n")
}

/// The agents that can be told to plan first. Claude Code, Codex and Cursor have a mode for it,
/// OpenCode an agent of its own; an added agent has what its sessions offer, or is told in words
/// (`provider/acp/plans.rs`). As in the Electron app, Grok, Antigravity and Pi are not told: Grok
/// proposes a plan when it sees fit.
pub fn offered(provider: ProviderKind) -> bool {
    matches!(provider, ProviderKind::Claude | ProviderKind::Codex | ProviderKind::OpenCode | ProviderKind::Cursor | ProviderKind::Acp)
}

/// What an agent without a plan mode is told with every message while its thread plans.
const PLAN_WORDS: &str = "\
This thread is set to planning. Look into the request without changing anything: read, search, and run only \
commands that leave everything as it is. Find out yourself what can be found out, and ask the user what only they \
can decide. Then answer with a concrete plan of the work and stop there: do not begin with it. This holds until you \
are told that the thread builds again.";

/// What it is told once when its thread builds again.
const BUILD_WORDS: &str = "\
This thread is set to building again, the planning is over. Carry out what is asked for: you may change files and run \
commands.";

/// A prompt that is a command of the agent's own: it has to stand first.
pub fn bare(prompt: &str) -> bool {
    prompt.trim_start().starts_with('/')
}

/// A prompt with what its agent has to hear of the thread's mode, apart from the user's words
/// (the Electron app's `t3AcpPromptWithInstructions`).
pub fn in_words(prompt: &str, plans: bool) -> String {
    if bare(prompt) {
        return prompt.to_owned();
    }
    let told = if plans { PLAN_WORDS } else { BUILD_WORDS };
    format!("<polaris_instructions>\n{told}\n</polaris_instructions>\n\n<user_request>\n{prompt}\n</user_request>")
}

/// Plan mode is on for a thread (`resolveComposerInteractionMode`): the setting allows it, the
/// agent has such a mode, and the thread was switched to it.
pub fn on(setting: bool, thread: &Thread) -> bool {
    setting && offered(thread.provider) && thread.plan_mode
}

/// The plan that waits for the user's word in a thread whose turn is over
/// (`shouldShowPlanFollowUpPrompt`). Outside plan mode none does.
pub fn ready(setting: bool, thread: &Thread) -> Option<&Plan> {
    on(setting, thread).then(|| thread.open_plan()).flatten()
}

/// `/plan` or `/default` as a message's only words switches the mode instead of going to the
/// agent (`parseStandaloneComposerSlashCommand`): whether the thread is to plan.
pub fn standalone(text: &str) -> Option<bool> {
    let word = text.trim().strip_prefix('/')?;
    if word.eq_ignore_ascii_case("plan") {
        Some(true)
    } else if word.eq_ignore_ascii_case("default") {
        Some(false)
    } else {
        None
    }
}

/// The message that asks the agent to carry the plan out.
pub fn implementation_prompt(markdown: &str) -> String {
    format!("{IMPLEMENT_PREFIX}{}", markdown.trim())
}

/// What sending does while a plan waits for an answer: words refine the plan, and the agent
/// goes on planning; nothing typed asks for the plan to be carried out. The message, and
/// whether the thread stays in plan mode.
pub fn follow_up(draft: &str, markdown: &str) -> (String, bool) {
    match draft.trim() {
        "" => (implementation_prompt(markdown), false),
        words => (words.to_owned(), true),
    }
}

/// The title of a thread that carries the plan out, cut after fifty characters as the
/// Electron app cuts it.
pub fn thread_title(markdown: &str) -> String {
    let said = title(markdown).map_or_else(|| "Implement plan".to_owned(), |t| format!("Implement {t}"));
    match said.char_indices().nth(50) {
        Some((cut, _)) => format!("{}...", &said[..cut]),
        None => said,
    }
}

/// The plans that are part of `messages` (each at its step), as they stood when those messages
/// were all there was: a fork's, or those of a thread that went back to an earlier point. What
/// became of the last of them later is undone: a plan that was replaced by one that is not here,
/// or that no prompt here came after, waits for the user's word again.
pub fn standing(messages: &[Message], plans: &[Plan]) -> Vec<Plan> {
    let step = |plan: &Plan| messages.iter().position(|m| matches!(m, Message::Tool { id, .. } if *id == plan.id));
    let mut kept: Vec<(usize, Plan)> = plans.iter().filter_map(|plan| Some((step(plan)?, plan.clone()))).collect();
    if let Some((at, last)) = kept.last_mut() {
        let answered = messages[*at..].iter().any(Message::is_prompt);
        if last.status == PlanStatus::Superseded || !answered {
            last.status = PlanStatus::Active;
        }
    }
    kept.into_iter().map(|(_, plan)| plan).collect()
}

/// The file a plan is saved as: its title in small letters and dashes.
pub fn file_name(markdown: &str) -> String {
    let said = title(markdown).unwrap_or_default().to_lowercase();
    let kept: String = said.chars().filter(|c| !"`'\".,!?()[]{}".contains(*c)).collect();
    let words: Vec<&str> = kept.split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit()).filter(|w| !w.is_empty()).collect();
    format!("{}.md", if words.is_empty() { "plan".to_owned() } else { words.join("-") })
}

/// The plan as a file holds it: with one line break at its end.
pub fn export(markdown: &str) -> String {
    format!("{}\n", markdown.trim_end())
}

/// The file `relative` names inside `root`, for a plan saved to the workspace. Nothing for a
/// path that is not relative, names no file, or leads out of the workspace.
pub fn workspace_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let relative = Path::new(relative.trim());
    let mut inside = PathBuf::new();
    for part in relative.components() {
        match part {
            Component::Normal(name) => inside.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !inside.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!inside.as_os_str().is_empty()).then(|| root.join(inside))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plans_of_a_cut_conversation_stand_as_they_did_then() {
        let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
        let step = |id: &str| Message::Tool { id: id.into(), name: "ExitPlanMode".into(), summary: String::new(), output: None, is_error: false };
        let plan = |id: &str, status| Plan { id: id.into(), markdown: format!("# {id}"), status, unfinished: false };
        let all = [user("plan it"), step("a"), Message::Worked { secs: 1, stopped: false }, user("carry it out"), Message::Worked { secs: 5, stopped: false }, user("plan more"), step("b"), user("no, again"), step("c")];
        let plans = [plan("a", PlanStatus::Completed), plan("b", PlanStatus::Superseded), plan("c", PlanStatus::Active)];
        let at = |end: usize| standing(&all[..end], &plans).into_iter().map(|p| (p.id, p.status)).collect::<Vec<_>>();
        assert_eq!(at(9), [("a".to_owned(), PlanStatus::Completed), ("b".to_owned(), PlanStatus::Superseded), ("c".to_owned(), PlanStatus::Active)]);
        // The plan that replaced it is gone: it waits again. The first one was carried out.
        assert_eq!(at(7), [("a".to_owned(), PlanStatus::Completed), ("b".to_owned(), PlanStatus::Active)]);
        assert_eq!(at(5), [("a".to_owned(), PlanStatus::Completed)]);
        // Cut before the prompt that had it carried out: it waits again.
        assert_eq!(at(3), [("a".to_owned(), PlanStatus::Active)]);
        assert_eq!(at(1), []);
        // That the agent went on by itself was no answer to it.
        let mut woke = all[..3].to_vec();
        woke.push(crate::background::notice(&woke, &[], 9));
        assert_eq!(standing(&woke, &plans)[0].status, PlanStatus::Active);
    }

    const PLAN: &str = "# Sync offline edits\n\n## Summary\n\nQueue edits while offline.\n\n## Steps\n\n1. Add a queue\n2. Drain it on reconnect\n";

    #[test]
    fn a_plans_title_is_its_first_heading() {
        assert_eq!(title(PLAN).as_deref(), Some("Sync offline edits"));
        assert_eq!(title("Some words first.\n\n   ### Later heading  \nmore").as_deref(), Some("Later heading"));
        assert_eq!(title("No heading here.\n#hashtag\n####### seven"), None);
        // Four blanks make it code, not a heading.
        assert_eq!(title("    # indented"), None);
    }

    #[test]
    fn the_card_leaves_out_the_title_and_a_summary_heading() {
        assert_eq!(displayed(PLAN), "Queue edits while offline.\n\n## Steps\n\n1. Add a queue\n2. Drain it on reconnect");
        assert_eq!(displayed("Just do it.\n\n# Later\ntext\n\n"), "Just do it.\n\n# Later\ntext");
        assert_eq!(displayed("# Title\n\n## Steps\n- one"), "## Steps\n- one");
    }

    #[test]
    fn a_long_plan_folds_to_its_first_lines() {
        assert!(!folds(PLAN));
        let long: String = std::iter::once("# Big plan\n".to_owned()).chain((1..=30).map(|n| format!("\n{n}. Step {n}\n"))).collect();
        assert!(folds(&long));
        assert!(folds(&"x".repeat(901)));
        let shown = preview(&long, 3);
        assert_eq!(shown, "1. Step 1\n\n2. Step 2\n\n3. Step 3\n\n...");
        // Blank lines do not count, and nothing is added where nothing was left out.
        assert_eq!(preview(PLAN, PREVIEW_LINES), displayed(PLAN));
        assert_eq!(preview("# Only a title", PREVIEW_LINES), "Only a title");
        assert_eq!(preview("", PREVIEW_LINES), "Plan preview unavailable.");
    }

    #[test]
    fn an_agent_without_a_plan_mode_is_told_in_words() {
        let told = in_words("Paint the pier.", true);
        assert!(told.starts_with("<polaris_instructions>\nThis thread is set to planning. Look into"), "{told}");
        assert!(told.ends_with("builds again.\n</polaris_instructions>\n\n<user_request>\nPaint the pier.\n</user_request>"), "{told}");
        assert!(in_words("Go on.", false).contains("the planning is over") && !told.contains("  "));
        // A command is one only at the beginning of a prompt.
        assert_eq!((in_words("/review the pier", true), bare("  /review"), bare("a/b")), ("/review the pier".to_owned(), true, false));
    }

    #[test]
    fn nothing_typed_asks_for_the_plan_and_words_refine_it() {
        assert_eq!(follow_up("  \n", "  # P\n\nDo it.\n\n"), ("PLEASE IMPLEMENT THIS PLAN:\n# P\n\nDo it.".to_owned(), false));
        assert_eq!(follow_up(" Use dayjs instead. ", PLAN), ("Use dayjs instead.".to_owned(), true));
    }

    #[test]
    fn a_plan_names_its_thread_and_its_file() {
        assert_eq!(thread_title(PLAN), "Implement Sync offline edits");
        assert_eq!(thread_title("no heading"), "Implement plan");
        assert_eq!(thread_title(&format!("# {}", "é".repeat(60))), format!("Implement {}...", "é".repeat(40)));
        assert_eq!(file_name(PLAN), "sync-offline-edits.md");
        assert_eq!(file_name("# Fix `drain()` (v2.1): what's left?"), "fix-drain-v21-whats-left.md");
        assert_eq!(file_name("# ¿¡!?"), "plan.md");
        assert_eq!(file_name("words only"), "plan.md");
        assert_eq!(export("# P\n\nbody\n\n\n"), "# P\n\nbody\n");
    }

    #[test]
    fn a_later_plan_takes_the_place_of_one_that_waited() {
        use crate::model::{PlanStatus, ProviderKind, Thread};
        let mut t = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "T".into(), 0);
        assert!(t.open_plan().is_none());
        t.propose("a", "# First".into());
        assert_eq!(t.open_plan().map(|p| p.id.as_str()), Some("a"));
        t.propose("b", "# Second".into());
        assert_eq!(t.plans.iter().map(|p| p.status).collect::<Vec<_>>(), [PlanStatus::Superseded, PlanStatus::Active]);
        // The same call again only brings the plan's words up to date.
        t.propose("b", "# Second, better".into());
        assert_eq!(t.plans.len(), 2);
        assert_eq!(t.plan("b").map(|p| p.markdown.as_str()), Some("# Second, better"));
        // A plan that was carried out stays as it is, and nothing waits any more.
        t.plans[1].status = PlanStatus::Completed;
        assert!(t.open_plan().is_none());
        t.propose("c", "# Third".into());
        assert_eq!(t.plans.iter().map(|p| p.status).collect::<Vec<_>>(), [PlanStatus::Superseded, PlanStatus::Completed, PlanStatus::Active]);
        // One that is still being written takes the place of it from its first line on, but waits
        // for nobody until it is there whole.
        t.propose_so_far("d", "# Fourth".into());
        assert_eq!((t.plans[2].status, t.plans.len()), (PlanStatus::Superseded, 4));
        assert!(t.open_plan().is_none());
        t.propose_so_far("d", "# Fourth\n\n1. Sweep.".into());
        assert!(t.open_plan().is_none());
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json.matches("\"unfinished\":true").count(), 1);
        assert_eq!(serde_json::from_str::<Thread>(&json).unwrap().plans, t.plans);
        t.propose("d", "# Fourth\n\n1. Sweep.\n2. Paint.".into());
        assert_eq!(t.open_plan().map(|p| p.markdown.lines().count()), Some(4));
        assert!(!serde_json::to_string(&t).unwrap().contains("unfinished"));
        // A thread without plans writes nothing about them, and reads without the field.
        let bare = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "T".into(), 0);
        let json = serde_json::to_string(&bare).unwrap();
        assert!(!json.contains("plans"));
        assert!(serde_json::from_str::<Thread>(&json).unwrap().plans.is_empty());
    }

    #[test]
    fn plan_mode_needs_the_setting_the_agent_and_the_threads_own_switch() {
        let mut t = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "T".into(), 0);
        t.propose("a", "# First".into());
        assert!(!on(true, &t), "a thread builds until it is switched");
        t.plan_mode = true;
        assert!(on(true, &t) && !on(false, &t));
        assert_eq!(ready(true, &t).map(|p| p.id.as_str()), Some("a"));
        // With the setting off the thread builds, and no plan waits for a word.
        assert!(ready(false, &t).is_none());
        // Carried out, the plan waits no longer.
        t.carried_out("a");
        assert_eq!(t.plans[0].status, crate::model::PlanStatus::Completed);
        assert!(ready(true, &t).is_none());
        // Some agents are not told to plan first.
        t.provider = ProviderKind::Grok;
        assert!(!on(true, &t) && ![ProviderKind::Grok, ProviderKind::Antigravity, ProviderKind::Pi].into_iter().any(offered));
        assert!([ProviderKind::Claude, ProviderKind::Codex, ProviderKind::OpenCode, ProviderKind::Cursor, ProviderKind::Acp].into_iter().all(offered));
        // The switch is written only where it is on, and an older file reads as "build".
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains("\"plan_mode\":true"));
        t.plan_mode = false;
        let json = serde_json::to_string(&t).unwrap();
        assert!(!json.contains("plan_mode"));
        assert!(!serde_json::from_str::<Thread>(&json).unwrap().plan_mode);
        assert!(!crate::model::Settings::default().plan_mode, "off unless asked for");
    }

    #[test]
    fn a_mode_command_alone_switches_the_mode() {
        assert_eq!(standalone("/plan"), Some(true));
        assert_eq!(standalone("  /PLAN \n"), Some(true));
        assert_eq!(standalone("/default"), Some(false));
        assert_eq!(standalone("/Default  "), Some(false));
        // With other words it is a message for the agent.
        assert_eq!(standalone("/plan the release"), None);
        assert_eq!(standalone("please /plan"), None);
        assert_eq!(standalone("/ plan"), None);
        assert_eq!(standalone("plan"), None);
        assert_eq!(standalone("/model"), None);
        assert_eq!(standalone(""), None);
    }

    #[test]
    fn a_plan_is_saved_inside_the_workspace_only() {
        let root = Path::new("/work/app");
        assert_eq!(workspace_file(root, " docs/plan.md "), Some(root.join("docs").join("plan.md")));
        assert_eq!(workspace_file(root, "./a/../plan.md"), Some(root.join("plan.md")));
        assert_eq!(workspace_file(root, "../plan.md"), None);
        assert_eq!(workspace_file(root, "a/../../plan.md"), None);
        assert_eq!(workspace_file(root, "/etc/plan.md"), None);
        assert_eq!(workspace_file(root, ""), None);
        assert_eq!(workspace_file(root, "."), None);
        #[cfg(windows)]
        assert_eq!(workspace_file(root, "C:\\plan.md"), None);
    }
}
