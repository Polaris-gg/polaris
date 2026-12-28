//! An agent that makes room in its context window by summing the talk up: a line across the
//! timeline (`ContextCompactionTimelineRow` in the Electron app).
//!
//! The line is kept as a step of the thread, "Context", with the rest of its words as what the
//! step was given: Polaris from before there was such a line shows it as a step that says so.

use crate::model::Message;

/// The name of the step.
const NAME: &str = "Context";
/// What its id begins with: a tool of an agent may have that name too.
const ID: &str = "polaris-compaction-";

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
fn tokens(n: u64) -> String {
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

/// The turn is over, and with it a compaction of which no end was told. `well`: the turn came
/// to its own end, so the talk was summed up.
pub fn settle(messages: &mut Vec<Message>, well: bool) {
    if messages.iter().any(runs) {
        note(messages, if well { Compaction::Done { before: None, after: None } } else { Compaction::Stopped });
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
            let mut all = vec![];
            note(&mut all, Compaction::Running);
            if let Some(well) = well {
                settle(&mut all, well);
                settle(&mut all, !well);
            }
            assert_eq!(all.len(), 1);
            label(&all[0], false)
        };
        assert_eq!([line(Some(true)), line(Some(false))], ["Context compacted", "Context compaction stopped"]);
        let mut none = vec![];
        settle(&mut none, true);
        assert!(none.is_empty(), "a turn without one gets none");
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
