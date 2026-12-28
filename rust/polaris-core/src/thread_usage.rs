//! What a thread used: its turns, the tokens the agent reported for each of them, and the tools
//! it called (the Electron app's `polaris/threadUsage/threadUsage.ts`).

use crate::model::{Message, Thread, UsageRecord};

/// One turn of a thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub input: u64,
    pub output: u64,
    pub tools: usize,
    /// The agent said how many tokens it took.
    pub told: bool,
}

/// The turns of a thread, oldest first.
pub fn turns(thread: &Thread, log: &[UsageRecord]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = vec![];
    // When each of them began. One without a time counts as begun with the one before it.
    let mut begun: Vec<u64> = vec![];
    for m in &thread.messages {
        match m {
            Message::User { at, .. } if m.starts_turn() => {
                begun.push(at.unwrap_or_else(|| begun.last().copied().unwrap_or(0)));
                turns.push(Turn::default());
            }
            Message::Tool { .. } if !crate::compaction::is(m) => {
                if let Some(turn) = turns.last_mut() {
                    turn.tools += 1;
                }
            }
            _ => {}
        }
    }
    // An agent reports at the end of its turn, and for each model it used: what it says belongs
    // to the turn that had begun last by then.
    for record in log.iter().filter(|r| r.thread.as_deref() == Some(thread.id.as_str())) {
        let Some(turn) = begun.partition_point(|at| *at <= record.at).checked_sub(1).and_then(|k| turns.get_mut(k)) else { continue };
        turn.input += record.input_tokens;
        turn.output += record.output_tokens;
        turn.told = true;
    }
    turns
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderKind;

    #[test]
    fn a_threads_turns_with_what_was_reported_for_them() {
        let user = |at: Option<u64>, steer: bool| Message::User { text: "go".into(), attachments: vec![], at, steer };
        let tool = |id: &str| Message::Tool { id: id.into(), name: "Bash".into(), summary: "ls".into(), output: None, is_error: false };
        let mut t = Thread::new("a".into(), "p".into(), ProviderKind::Claude, "t".into(), 1);
        t.messages = vec![user(Some(100), false), tool("1"), tool("2"), user(Some(110), true), tool("3"), user(Some(200), false), user(None, false), tool("4")];
        crate::compaction::note(&mut t.messages, crate::compaction::Compaction::Running);
        let rec = |thread: Option<&str>, at: u64, input: u64, output: u64| UsageRecord {
            at,
            project_id: "p".into(),
            provider: ProviderKind::Claude,
            model: "m".into(),
            cost_usd: 0.0,
            input_tokens: input,
            output_tokens: output,
            thread: thread.map(str::to_owned),
        };
        let log = [
            rec(Some("a"), 50, 9, 9),
            rec(Some("a"), 130, 10, 1),
            // A second model in the same turn, another thread's turn, and one from before threads were noted.
            rec(Some("a"), 130, 5, 2),
            rec(Some("b"), 130, 99, 99),
            rec(None, 130, 99, 99),
        ];
        let all = turns(&t, &log);
        assert_eq!(all[0], Turn { input: 15, output: 3, tools: 3, told: true }, "a steered turn is one turn");
        assert_eq!(all[1], Turn::default());
        assert_eq!(all[2], Turn { tools: 1, ..Turn::default() }, "a compaction is no tool");
        assert_eq!(all.len(), 3);
        // With one time for two turns the later one has it.
        assert_eq!(turns(&t, &[rec(Some("a"), 230, 7, 7)])[2].input, 7);
    }
}
