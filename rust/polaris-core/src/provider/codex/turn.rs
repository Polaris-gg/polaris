//! A turn as Codex tells of it, and what the app is told of that.

use super::agents::Agents;
use super::asks::later;
use super::items::{COMPACTION, tool_item, tool_result};
use super::steer::Stage;
use super::work::Commands;
use crate::background::Work;
use crate::compaction::Compaction;
use crate::marks::Point;
use crate::provider::{AgentEvent, short};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// What a turn took in and gave out, from what Codex tells after each call of the model
/// (`provider/CodexTurnTokenUsage.ts` in the Electron app).
#[derive(Default)]
pub(super) struct Tally {
    /// The whole thread's tokens, in and out, when they were told last.
    before: Option<(u64, u64)>,
    input: u64,
    output: u64,
}

impl Tally {
    /// `counts`: it was told for the turn that runs. Its totals are the thread's, so what they
    /// grew by is the turn's; the first ones, and ones that shrank, have nothing to be held
    /// against, and there the last call counts.
    pub(super) fn told(&mut self, usage: &Value, counts: bool) {
        let of = |v: &Value| (v["inputTokens"].as_u64().unwrap_or(0), v["outputTokens"].as_u64().unwrap_or(0));
        let now = of(&usage["total"]);
        let (input, output) = match self.before.replace(now) {
            Some(was) if was.0 <= now.0 && was.1 <= now.1 => (now.0 - was.0, now.1 - was.1),
            _ => of(&usage["last"]),
        };
        if counts {
            self.input += input;
            self.output += output;
        }
    }

    /// What was counted since the last time.
    pub(super) fn take(&mut self) -> (u64, u64) {
        (std::mem::take(&mut self.input), std::mem::take(&mut self.output))
    }
}

#[derive(Default)]
pub(super) struct Turn {
    /// Codex's names for this thread, and for the turn that ran in it last.
    pub(super) own: String,
    id: Option<String>,
    /// A turn was asked for, or runs.
    on: bool,
    tally: Tally,
    pub(super) agents: Agents,
    pub(super) commands: Commands,
    /// The files of the changes that were announced, by the item: a request for leave names
    /// only the item.
    pub(super) files: HashMap<String, Vec<String>>,
    /// The message whose words went out last, while nothing else has since (see [`piece`]).
    pub(super) writing: Option<String>,
    /// The messages that came as they were written.
    streamed: HashSet<String>,
    /// The plan it writes, as far as it is.
    plan: String,
    /// The error that was told last. A turn that fails of it names it again.
    error: Option<String>,
    /// It is over, and failed.
    pub(super) failed: bool,
    /// Agents it started were still at work when it was over.
    pub(super) outlived: bool,
}

impl Turn {
    pub(super) fn told(&mut self, method: &str, p: &Value) -> Vec<AgentEvent> {
        let item = &p["item"];
        if method == "item/started"
            && item["type"] == "fileChange"
            && let Some(id) = item["id"].as_str()
        {
            let paths: Vec<String> = item["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).map(str::to_owned).collect();
            if !paths.is_empty() {
                self.files.insert(id.to_owned(), paths);
            }
        }
        let thread = p["threadId"].as_str().filter(|_| !self.own.is_empty()).unwrap_or(&self.own);
        self.commands.note(method, p, thread, &self.own);
        if method == "turn/completed" {
            self.commands.turn_over(thread, p["turn"]["status"] == "completed");
        }
        // An agent that this one started has a thread of its own.
        if thread != self.own {
            return self.agents.news(thread, method, p);
        }
        let mut out = vec![];
        match method {
            "turn/started" => {
                self.id = p["turn"]["id"].as_str().map(str::to_owned);
                self.on = true;
                out.extend(self.id.clone().map(|last| AgentEvent::Mark(Point { session: self.own.clone(), last })));
            }
            // After each call of the model, and once for the turns before when a thread is resumed.
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                self.tally.told(usage, self.id.is_some() && p["turnId"].as_str() == self.id.as_deref());
                out.push(AgentEvent::Context { used: usage["last"]["totalTokens"].as_u64().filter(|n| *n > 0), window: usage["modelContextWindow"].as_u64() });
            }
            "item/agentMessage/delta" => {
                let id = p["itemId"].as_str().unwrap_or_default();
                if !self.streamed.contains(id) {
                    self.streamed.insert(id.to_owned());
                }
                out.push(AgentEvent::Text(piece(&mut self.writing, id, p["delta"].as_str().unwrap_or_default())));
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.writing = None;
                out.push(AgentEvent::Thinking(p["delta"].as_str().unwrap_or_default().into()));
            }
            // Line by line: with each one the plan is drawn anew.
            "item/plan/delta" => {
                let delta = p["delta"].as_str().unwrap_or_default();
                self.plan.push_str(delta);
                let lines = self.plan.rfind('\n').filter(|_| delta.contains('\n')).map_or("", |end| self.plan[..end].trim_end());
                if let Some(id) = p["itemId"].as_str().filter(|_| !lines.trim().is_empty()) {
                    out.push(AgentEvent::PlanSoFar { id: id.to_owned(), markdown: lines.to_owned() });
                }
            }
            // The agent's list of steps (its `update_plan` tool), whole each time. It is no plan
            // that waits for the user's word.
            "turn/plan/updated" => out.push(AgentEvent::Todo(crate::todo::written(&p["plan"], "step"))),
            "item/started" => {
                if item["type"] == COMPACTION {
                    out.push(AgentEvent::Compaction(Compaction::Running));
                } else if let Some(told) = self.agents.call(item, false) {
                    out = told;
                } else if let Some((id, name, summary)) = tool_item(item) {
                    out.push(AgentEvent::ToolUse { id, name, summary });
                }
                if !out.is_empty() {
                    self.writing = None;
                }
            }
            "item/completed" => {
                if item["type"] == "agentMessage" {
                    let (id, ask) = (item["id"].as_str().unwrap_or_default(), later(item));
                    // A short one may come whole. If a question is all there is to it, it shows
                    // as that alone.
                    let whole = !self.streamed.remove(id);
                    let text = item["text"].as_str().filter(|text| whole && !text.trim().is_empty());
                    if let Some(text) = text.filter(|text| !ask.as_ref().is_some_and(|ask| ask.questions[0].question == text.trim())) {
                        out.push(AgentEvent::Text(piece(&mut self.writing, id, text)));
                    }
                    out.push(AgentEvent::Said);
                    // It asks and goes on: the question is a step that is over, and waits for
                    // an answer as long as it takes.
                    if let Some(ask) = ask {
                        self.writing = None;
                        out.push(AgentEvent::ToolUse { id: ask.id.clone(), name: ask.tool.clone(), summary: ask.questions[0].question.clone() });
                        out.push(AgentEvent::ToolResult { id: ask.id.clone(), output: String::new(), is_error: false });
                        out.push(AgentEvent::Ask(ask));
                    }
                } else if item["type"] == "reasoning" {
                    out.push(AgentEvent::Said);
                } else if item["type"] == COMPACTION {
                    // Codex does not say how much room it made.
                    out.push(AgentEvent::Compaction(Compaction::Done { before: None, after: None }));
                } else if item["type"] == "plan" {
                    let written = std::mem::take(&mut self.plan);
                    let markdown = item["text"].as_str().filter(|text| !text.trim().is_empty()).unwrap_or(&written).to_owned();
                    // It is a step of the turn, which is over then.
                    if let Some(id) = item["id"].as_str().filter(|_| !markdown.trim().is_empty()) {
                        out.push(AgentEvent::Plan { id: id.to_owned(), markdown });
                        out.push(AgentEvent::ToolResult { id: id.to_owned(), output: String::new(), is_error: false });
                    }
                } else {
                    out = self.agents.call(item, true).unwrap_or_else(|| tool_result(item));
                }
            }
            "error" if p["willRetry"] != true => {
                let why = short(p["error"]["message"].as_str().unwrap_or("codex reported an error"), 400);
                self.error = Some(why.clone());
                out.push(AgentEvent::Error(why));
            }
            "turn/completed" => {
                (self.on, self.outlived, self.failed) = (false, self.agents.at_work(), p["turn"]["status"] == "failed");
                // What it was writing when it was stopped ends there.
                out.push(AgentEvent::Said);
                if self.failed {
                    let why = short(p["turn"]["error"]["message"].as_str().unwrap_or("the turn failed"), 400);
                    if self.error.as_ref() != Some(&why) {
                        out.push(AgentEvent::Error(why));
                    }
                }
            }
            _ => {}
        }
        out
    }

    /// The helper that a request comes from, by the thread it has of its own.
    pub(super) fn helper(&self, p: &Value) -> Option<String> {
        let thread = p["threadId"].as_str().or(p["conversationId"].as_str())?;
        (!self.own.is_empty() && thread != self.own).then(|| thread.to_owned())
    }

    pub(super) fn stage(&self) -> Stage<'_> {
        match &self.id {
            _ if !self.on => Stage::Over,
            Some(id) => Stage::On(id),
            None => Stage::Ahead,
        }
    }

    /// A turn was asked for.
    pub(super) fn begins(&mut self) {
        (self.id, self.on, self.failed, self.outlived) = (None, true, false, false);
        (self.writing, self.error) = (None, None);
    }

    /// The one that was asked for does not begin.
    pub(super) fn fails(&mut self) {
        (self.on, self.failed) = (false, true);
    }

    /// What goes on in the background: the commands of turns that are over, and all agents that
    /// are at work.
    pub(super) fn work(&self) -> Vec<Work> {
        self.agents.work().chain(self.commands.work()).collect()
    }

    /// Whether something would go on after the turn.
    pub(super) fn goes_on(&self) -> bool {
        self.agents.at_work() || self.commands.work().next().is_some()
    }

    /// The turns that run, this one and those of its agents: the thread of each, and its name.
    pub(super) fn running(&self) -> impl Iterator<Item = (&str, &str)> {
        let own = self.id.as_deref().filter(|_| self.on).map(|id| (self.own.as_str(), id));
        own.into_iter().chain(self.agents.running())
    }

    /// What the turn and its agents took in and gave out since the last time, by the model.
    /// `model`: the turn's own.
    pub(super) fn spent(&mut self, model: &str) -> Vec<(String, u64, u64)> {
        let (input, output) = self.tally.take();
        let mut spent = vec![(model.to_owned(), input, output)];
        for (own, (more_in, more_out)) in self.agents.spent() {
            let own = own.unwrap_or(model);
            match spent.iter_mut().find(|(name, ..)| name == own) {
                Some((_, input, output)) => (*input, *output) = (*input + more_in, *output + more_out),
                None => spent.push((own.to_owned(), more_in, more_out)),
            }
        }
        spent
    }
}

/// What goes on for a piece of an agent message. Codex sends each of its messages as an item
/// of its own, and what an agent writes on end is one reply here: a message that follows
/// another begins a new paragraph, where its words used to be glued to the last of the one
/// before. After a thought or a step (`writing` is `None` then) the reply begins anew anyway.
fn piece(writing: &mut Option<String>, item: &str, delta: &str) -> String {
    let apart = writing.as_deref().is_some_and(|last| last != item);
    *writing = Some(item.to_owned());
    if apart { format!("\n\n{delta}") } else { delta.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_turns_tokens_are_what_the_threads_grew_by() {
        let usage = |total: (u64, u64), last: (u64, u64)| json!({"total": {"inputTokens": total.0, "outputTokens": total.1}, "last": {"inputTokens": last.0, "outputTokens": last.1}});
        // A new thread: the first call has nothing before it.
        let mut new = Tally::default();
        new.told(&usage((100, 10), (100, 10)), true);
        new.told(&usage((250, 15), (150, 5)), true);
        assert_eq!((new.input, new.output), (250, 15));
        // A thread that goes on: what the turns before took is told first, and is not this one's.
        let mut on = Tally::default();
        on.told(&usage((900, 90), (100, 10)), false);
        on.told(&usage((1000, 95), (100, 5)), true);
        // Told twice, and a total that starts anew.
        on.told(&usage((1000, 95), (100, 5)), true);
        on.told(&usage((40, 4), (40, 4)), true);
        assert_eq!((on.input, on.output), (140, 9));
    }

    /// A notification as the app-server writes it (from a run the Electron app recorded).
    #[test]
    fn a_plan_update_is_the_agents_list_of_steps() {
        use crate::todo::{Op, Status, Todo};
        let frame = json!({"method":"turn/plan/updated","params":{"threadId":"01a0","turnId":"01a1","explanation":null,"plan":[{"step":"Inspect package.json","status":"inProgress"},{"step":"Inspect tsconfig.json","status":"pending"},{"step":"Report completion","status":"completed"}]}});
        let step = |text: &str, status: Status| Todo { text: text.into(), status };
        assert_eq!(
            crate::todo::written(&frame["params"]["plan"], "step"),
            Op::Write(vec![step("Inspect package.json", Status::Running), step("Inspect tsconfig.json", Status::Pending), step("Report completion", Status::Completed)])
        );
    }

    /// `proposed_plan` among the Electron app's recordings.
    #[test]
    fn a_plan_is_handed_in_and_ends_the_turn() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let mut hear = |method: &str, p: Value| turn.told(method, &p);
        assert!(hear("item/started", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": ""}})).is_empty());
        for delta in ["1. **Find", " the boundary.**"] {
            assert!(hear("item/plan/delta", json!({"threadId": "t", "turnId": "u", "itemId": "u-plan", "delta": delta})).is_empty());
        }
        let plan = |markdown: &str| [AgentEvent::Plan { id: "u-plan".into(), markdown: markdown.into() }, AgentEvent::ToolResult { id: "u-plan".into(), output: String::new(), is_error: false }];
        assert_eq!(hear("item/completed", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": "1. Find it."}})), plan("1. Find it."));
        // Should the end not have it, it is what was written.
        hear("item/plan/delta", json!({"threadId": "t", "turnId": "u", "itemId": "u-plan", "delta": "2. Then."}));
        assert_eq!(hear("item/completed", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": ""}})), plan("2. Then."));
        assert!(hear("item/completed", json!({"threadId": "t", "turnId": "u", "item": {"type": "plan", "id": "u-plan", "text": ""}})).is_empty(), "nothing was written");
    }

    #[test]
    fn a_plan_shows_while_it_is_written_line_by_line() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let mut write = |delta: &str| turn.told("item/plan/delta", &json!({"threadId": "t", "turnId": "u", "itemId": "u-plan", "delta": delta}));
        let so_far = |markdown: &str| [AgentEvent::PlanSoFar { id: "u-plan".into(), markdown: markdown.into() }];
        assert!(write("\n").is_empty() && write("# Mo").is_empty());
        assert_eq!(write("or\n\n1. Me"), so_far("\n# Moor"));
        assert!(write("asure the").is_empty(), "no line of it ended");
        assert_eq!(write(" pier.\n2. Tie up"), so_far("\n# Moor\n\n1. Measure the pier."));
    }

    #[test]
    fn a_question_it_does_not_wait_on_is_a_step_and_stays_open() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let item = json!({"type": "agentMessage", "id": "m_1", "text": "Which branch?", "delivery": "async", "questions": [{"title": "Which branch?", "options": ["main", "dev"]}]});
        let told = turn.told("item/completed", &json!({"threadId": "t", "turnId": "u", "item": item}));
        let step = |name: &str, summary: &str| AgentEvent::ToolUse { id: "m_1".into(), name: name.into(), summary: summary.into() };
        assert_eq!(told[..3], [AgentEvent::Said, step(crate::questions::TOOL, "Which branch?"), AgentEvent::ToolResult { id: "m_1".into(), output: String::new(), is_error: false }]);
        assert!(matches!(&told[3..], [AgentEvent::Ask(ask)] if ask.later && ask.id == "m_1"));
        // With words of its own around the question, these are a reply.
        let more = json!({"type": "agentMessage", "id": "m_4", "text": "Two ways lead there.", "delivery": "async", "questions": [{"title": "Which one?", "options": []}]});
        assert_eq!(turn.told("item/completed", &json!({"threadId": "t", "item": more}))[..2], [AgentEvent::Text("Two ways lead there.".into()), AgentEvent::Said]);
        // What it writes next is a reply of its own, and the turn's end is what it always was.
        assert_eq!(turn.told("item/agentMessage/delta", &json!({"threadId": "t", "itemId": "m_2", "delta": "Meanwhile"})), [AgentEvent::Text("Meanwhile".into())]);
        turn.begins();
        turn.told("turn/completed", &json!({"threadId": "t", "turn": {"id": "u", "status": "completed"}}));
        assert!(turn.stage() == Stage::Over && !turn.goes_on());
    }

    /// As in `thread_fork_native` among the Electron app's recordings of Codex.
    #[test]
    fn a_message_that_comes_whole_is_not_lost() {
        let mut turn = Turn::default();
        turn.own = "t".into();
        let mut hear = |method: &str, p: Value| turn.told(method, &p);
        let over = |id: &str, text: &str| json!({"threadId": "t", "turnId": "u", "item": {"type": "agentMessage", "id": id, "text": text, "phase": "final_answer", "delivery": null, "questions": null}});
        assert_eq!(hear("item/completed", over("m1", "fork native ok")), [AgentEvent::Text("fork native ok".into()), AgentEvent::Said]);
        // One that was streamed is there already, and the next is told apart from it.
        hear("item/agentMessage/delta", json!({"threadId": "t", "itemId": "m2", "delta": "Done."}));
        assert_eq!(hear("item/completed", over("m2", "Done.")), [AgentEvent::Said]);
        assert_eq!(hear("item/completed", over("m3", "And tested.")), [AgentEvent::Text("\n\nAnd tested.".into()), AgentEvent::Said]);
        assert_eq!(hear("item/completed", over("m4", "")), [AgentEvent::Said]);
    }

    #[test]
    fn a_request_of_a_helpers_is_told_apart_from_the_agents_own() {
        let mut turn = Turn::default();
        assert_eq!(turn.helper(&json!({"threadId": "x"})), None, "nobody knows its own name yet");
        turn.own = "t".into();
        assert_eq!(turn.helper(&json!({"threadId": "t"})), None);
        assert_eq!(turn.helper(&json!({})), None);
        assert_eq!(turn.helper(&json!({"threadId": "x"})).as_deref(), Some("x"));
        assert_eq!(turn.helper(&json!({"conversationId": "x"})).as_deref(), Some("x"), "as older versions name it");
    }

    #[test]
    fn a_message_that_follows_another_begins_a_paragraph() {
        let mut writing = None;
        assert_eq!(piece(&mut writing, "m1", "Looking at it."), "Looking at it.");
        assert_eq!(piece(&mut writing, "m1", " One moment."), " One moment.");
        assert_eq!(piece(&mut writing, "m2", "Found it."), "\n\nFound it.");
        assert_eq!(piece(&mut writing, "m2", " Fixed."), " Fixed.");
        // After a thought or a step the app begins a new reply by itself.
        writing = None;
        assert_eq!(piece(&mut writing, "m3", "Done."), "Done.");
    }
}
