//! An agent that makes room in its context window by summing the talk up: a line across the
//! timeline (`ContextCompactionTimelineRow` in the Electron app).
//!
//! The line is kept as a step of the thread, "Context", with the rest of its words as what the
//! step was given: Polaris from before there was such a line shows it as a step that says so.

use crate::model::{ContextUse, Message, ProviderKind, Thread};

/// The name of the step.
const NAME: &str = "Context";
/// What its id begins with: a tool of an agent may have that name too.
const ID: &str = "polaris-compaction-";

/// The prompt that asks an agent for nothing else. It is a turn of its own, whichever way the
/// agent has to be asked.
pub const COMMAND: &str = "/compact";

/// `prompt` with `attached` files and quotes is that prompt.
pub fn asked(prompt: &str, attached: usize) -> bool {
    attached == 0 && prompt.trim().eq_ignore_ascii_case(COMMAND)
}

/// The agent makes room when it is asked to. The others do so by themselves, if at all.
pub fn offered(p: ProviderKind) -> bool {
    use ProviderKind::{Claude, Codex, Grok, OpenCode, Pi};
    matches!(p, Claude | Codex | OpenCode | Pi | Grok)
}

/// The thread's agent has a talk in its session that can be summed up.
pub fn possible(t: &Thread) -> bool {
    offered(t.provider) && (t.session_id.is_some() || crate::marks::start(t).is_some()) && t.messages.iter().any(|m| matches!(m, Message::User { text, attachments, .. } if !asked(text, attachments.len())))
}

/// The latest turn of a thread was started to make room.
pub fn is_turn(t: &Thread) -> bool {
    offered(t.provider) && matches!(t.messages.iter().rfind(|m| m.starts_turn()), Some(Message::User { text, attachments, .. }) if asked(text, attachments.len()))
}

/// An agent left alone this long with this many tokens in its context reads them all again when
/// it goes on: its provider has forgotten them. Making room first saves that.
const COLD_AFTER: u64 = 70 * 60;
const MUCH: u64 = 100_000;

/// "Resume with less context" is worth offering at `now` (`shouldOfferResumeCompaction`): not
/// again right after it was done.
pub fn advised(t: &Thread, now: u64) -> bool {
    t.provider == ProviderKind::Claude && possible(t) && !is_turn(t) && t.context.is_some_and(|c| c.used >= MUCH && now.saturating_sub(c.at) >= COLD_AFTER)
}

/// News of a compaction. An agent runs one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compaction {
    Running,
    /// Tokens in the context before and after, as far as the agent says.
    Done { before: Option<u64>, after: Option<u64> },
    Failed,
    /// It ended without a word of how: the turn was stopped, or is over.
    Stopped,
}

impl Compaction {
    /// What the line says after "Context" (`contextCompactionLabel`).
    fn words(self) -> String {
        match self {
            Compaction::Running => "is being compacted".to_owned(),
            Compaction::Done { before: Some(before), after: Some(after) } => format!("compacted {} → {} tokens", tokens(before), tokens(after)),
            Compaction::Done { .. } => "compacted".to_owned(),
            Compaction::Failed => "compaction failed".to_owned(),
            Compaction::Stopped => "compaction stopped".to_owned(),
        }
    }
}

/// A number of tokens (`formatTokens`): "980", "9.5K", "155K", "1.2M".
pub fn tokens(n: u64) -> String {
    let short = |by: f64, unit: char| {
        let n = n as f64 / by;
        let digits = if n >= 100.0 { 0 } else if n >= 10.0 { 1 } else { 2 };
        let said = format!("{n:.digits$}");
        let said = if said.contains('.') { said.trim_end_matches('0').trim_end_matches('.') } else { &said };
        format!("{said}{unit}")
    };
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => short(1e3, 'K'),
        _ => short(1e6, 'M'),
    }
}

/// `m` is such a line, and no step.
pub fn is(m: &Message) -> bool {
    matches!(m, Message::Tool { id, name, .. } if name == NAME && id.starts_with(ID))
}

/// `m` is the line of a compaction whose end was not told.
pub fn runs(m: &Message) -> bool {
    is(m) && matches!(m, Message::Tool { output: None, .. })
}

/// What the line says; empty for any other message. `active`: its turn still runs. Where that
/// is over and the end was never told (Polaris was closed meanwhile), it stopped with the turn.
pub fn label(m: &Message, active: bool) -> String {
    match m {
        Message::Tool { output: None, .. } if is(m) && active => "Compacting context".to_owned(),
        Message::Tool { output: None, .. } if is(m) => format!("{NAME} {}", Compaction::Stopped.words()),
        Message::Tool { summary, .. } if is(m) => format!("{NAME} {summary}"),
        _ => String::new(),
    }
}

/// The turn is over at `now`, and with it a compaction of which no end was told. `well`: the
/// turn came to its own end, so the talk was summed up.
pub fn settle(t: &mut Thread, well: bool, now: u64) {
    if t.messages.iter().any(runs) {
        let news = if well { Compaction::Done { before: None, after: None } } else { Compaction::Stopped };
        note(&mut t.messages, news);
        t.context = left(t.context, news, now);
    }
}

/// What is known of the agent's context window after such news at `now`. An agent that summed the
/// talk up and does not say what that left has less in it than was last known: then nothing is
/// known, until it says so again.
pub fn left(known: Option<ContextUse>, news: Compaction, now: u64) -> Option<ContextUse> {
    match news {
        Compaction::Done { after: Some(_), .. } => known.map(|c| ContextUse { at: now, ..c }),
        Compaction::Done { after: None, .. } => None,
        _ => known,
    }
}

/// Notes in a thread how its compaction is doing: on the line of the one that runs, else on a
/// new line. `true`: a line was added.
pub fn note(messages: &mut Vec<Message>, news: Compaction) -> bool {
    let over = (news != Compaction::Running).then(String::new);
    if let Some(Message::Tool { summary, output, is_error, .. }) = messages.iter_mut().rev().find(|m| runs(m)) {
        (*summary, *output, *is_error) = (news.words(), over, news == Compaction::Failed);
        return false;
    }
    if news == Compaction::Stopped {
        return false;
    }
    messages.push(Message::Tool { id: format!("{ID}{}", messages.len()), name: NAME.to_owned(), summary: news.words(), output: over, is_error: news == Compaction::Failed });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compaction_is_asked_for_with_a_prompt_of_its_own() {
        assert!(asked("/compact", 0) && asked("  /Compact\n", 0));
        assert!(!asked("/compact", 1) && !asked("/compact the notes", 0) && !asked("compact", 0));
        let user = |text: &str| Message::User { text: text.into(), attachments: vec![], at: None, steer: false };
        let mut t = Thread::new("a".into(), "p".into(), ProviderKind::Claude, "t".into(), 1);
        assert!(!is_turn(&t));
        *t.messages = vec![user("/compact"), user("hello")];
        assert!(!is_turn(&t));
        *t.messages = vec![user("hello"), user("/compact")];
        assert!(is_turn(&t));
        t.provider = ProviderKind::Cursor;
        assert!(!is_turn(&t), "to an agent that cannot be asked to it is a prompt like any other");
        t.provider = ProviderKind::Claude;
        *t.messages = vec![user("/compact")];
        t.session_id = Some("s".into());
        assert!(!possible(&t), "nothing was said yet");
        t.messages.push(user("hello"));
        assert!(possible(&t));
        // Worth it for a long talk that was left alone.
        let hour = 3600;
        t.context = Some(ContextUse { used: 100_000, window: None, at: 1_000 });
        assert!(!advised(&t, 1_000 + hour) && advised(&t, 1_000 + 2 * hour));
        t.context = Some(ContextUse { used: 99_999, window: None, at: 1_000 });
        assert!(!advised(&t, 1_000 + 2 * hour));
        t.context = Some(ContextUse { used: 500_000, window: None, at: 1_000 });
        t.messages.push(user("/compact"));
        assert!(!advised(&t, 1_000 + 2 * hour), "that was just done");
        t.messages.pop();
        t.provider = ProviderKind::Codex;
        assert!(possible(&t) && !advised(&t, 1_000 + 2 * hour), "Claude's sessions only");
        t.provider = ProviderKind::Cursor;
        assert!(!possible(&t));
        (t.provider, t.session_id) = (ProviderKind::Claude, None);
        assert!(!possible(&t), "a session of its own has yet to begin");
        // It goes on in a copy of one, though.
        t.marks = vec![crate::marks::Mark { at: 1, provider: ProviderKind::Claude, point: crate::marks::Point { session: "s".into(), last: "u7".into() } }];
        t.back = crate::marks::back(&t, false);
        assert!(possible(&t));
    }

    #[test]
    fn one_line_tells_how_it_went() {
        let mut all = vec![Message::Tool { id: "t1".into(), name: "Bash".into(), summary: "ls".into(), output: None, is_error: false }];
        assert!(!note(&mut all, Compaction::Stopped), "nothing runs that could stop");
        assert!(note(&mut all, Compaction::Running));
        assert!(runs(&all[1]) && !is(&all[0]));
        assert_eq!(label(&all[1], true), "Compacting context");
        assert_eq!(label(&all[1], false), "Context compaction stopped", "the app was closed meanwhile");
        assert!(!note(&mut all, Compaction::Done { before: Some(155_000), after: Some(22_400) }), "the same line");
        assert_eq!((all.len(), runs(&all[1]), label(&all[1], true).as_str()), (2, false, "Context compacted 155K → 22.4K tokens"));
        // Told only when it was over, as a compaction of its own.
        assert!(note(&mut all, Compaction::Done { before: Some(9_000), after: None }));
        assert_eq!(label(&all[2], false), "Context compacted");
        note(&mut all, Compaction::Running);
        note(&mut all, Compaction::Stopped);
        assert_eq!(label(&all[3], false), "Context compaction stopped");
        note(&mut all, Compaction::Failed);
        assert_eq!(label(&all[4], false), "Context compaction failed");
        assert_eq!(label(&all[0], false), "");
    }

    #[test]
    fn a_turn_that_ends_ends_its_compaction() {
        let line = |well: Option<bool>| {
            let mut t = thread();
            note(&mut t.messages, Compaction::Running);
            if let Some(well) = well {
                settle(&mut t, well, 9);
                settle(&mut t, !well, 9);
            }
            assert_eq!(t.messages.len(), 1);
            (label(&t.messages[0], false), t.context.is_some())
        };
        assert_eq!(line(Some(true)), ("Context compacted".to_owned(), false), "what was in the window before no longer is");
        assert_eq!(line(Some(false)), ("Context compaction stopped".to_owned(), true));
        let mut none = thread();
        settle(&mut none, true, 9);
        assert!(none.messages.is_empty() && none.context.is_some(), "a turn without one gets none");
    }

    #[test]
    fn a_figure_from_before_a_compaction_is_forgotten() {
        let known = thread().context;
        assert_eq!(left(known, Compaction::Done { before: Some(9), after: Some(4) }, 7).map(|c| c.at), Some(7), "the agent said what is left");
        assert_eq!(left(known, Compaction::Done { before: Some(9), after: None }, 7), None);
        for other in [Compaction::Running, Compaction::Failed, Compaction::Stopped] {
            assert_eq!(left(known, other, 7), known);
        }
    }

    fn thread() -> Thread {
        let mut t = Thread::new("a".into(), "p".into(), ProviderKind::OpenCode, "t".into(), 1);
        t.context = Some(ContextUse { used: 100_000, window: Some(200_000), at: 1 });
        t
    }

    #[test]
    fn a_tool_of_that_name_is_a_step() {
        assert!(!is(&Message::Tool { id: "toolu_1".into(), name: "Context".into(), summary: String::new(), output: None, is_error: false }));
    }

    #[test]
    fn tokens_read_short() {
        assert_eq!([980, 1_000, 9_500, 10_040, 155_000, 199_999, 1_234_567].map(tokens), ["980", "1K", "9.5K", "10K", "155K", "200K", "1.23M"]);
    }
}
