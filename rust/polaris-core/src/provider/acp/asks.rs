//! What an ACP agent asks leave for (`session/request_permission`): whether the user is asked,
//! and what the answer is made of.

use super::forms::{form_content, form_refused};
use super::steps::{tool_name, tool_output};
use super::turn::{How, Pending};
use super::{Asks, own, subs};
use crate::catalog::Access;
use crate::provider::{ASKED, Answer, Ask, AskKind, Choice, Decision, Offer, Question, short, whole};
use serde_json::{Value, json};
use std::collections::HashSet;

/// A permission request's answer: the option that was picked, or none of them.
pub(super) fn settled(option: Option<String>) -> Value {
    match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

pub(super) fn permission_outcome(params: &Value, access: Access) -> Value {
    settled(pick_option(params, access))
}

/// Which of a permission request's options to take where nobody is there to ask: the access
/// level decides (see [`allows`]). A question the agent asks (`interaction_…`) is cancelled.
pub fn pick_option(params: &Value, access: Access) -> Option<String> {
    if is_question(params) {
        return None;
    }
    pick(params, allows(params["toolCall"]["kind"].as_str(), access))
}

/// The option that allows, or the one that refuses: for this once where there is such a one.
pub(super) fn pick(params: &Value, allow: bool) -> Option<String> {
    let kinds: &[&str] = if allow { &["allow_once", "allow_always"] } else { &["reject_once", "reject_always"] };
    let options = params["options"].as_array()?;
    kinds
        .iter()
        .find_map(|k| options.iter().find(|o| o["kind"] == *k && o["optionId"].as_str().is_some_and(|i| !i.trim().is_empty())))
        .and_then(|o| o["optionId"].as_str().map(str::to_owned))
}

/// ACP's tool kinds that only look.
fn looks(kind: Option<&str>) -> bool {
    matches!(kind, Some("read" | "search" | "think"))
}

/// ACP's tool kinds that change files.
pub(super) fn changes_files(kind: Option<&str>) -> bool {
    matches!(kind, Some("edit" | "delete" | "move"))
}

/// What the access level allows where nobody is there to ask: Full and Auto everything,
/// Auto-accept edits changes to files, Supervised nothing (as OpenCode's `deny` does). Looking
/// is allowed throughout, as in the Electron app.
fn allows(kind: Option<&str>, access: Access) -> bool {
    looks(kind)
        || match access {
            Access::Full | Access::Auto => true,
            Access::AutoEdits => changes_files(kind),
            Access::Supervised => false,
        }
}

/// Whether a permission request is the user's to answer, where somebody is there: the Electron
/// app's `acpPermissionDisposition` for an agent that runs without a sandbox of ours. Looking
/// never asks; Supervised asks for the rest; Auto-accept edits asks for what is not a change
/// to files; Auto and Full access allow. Grok decides the ordinary itself under Auto and asks
/// only what its own check refused: that is the user's.
pub(super) fn needs_user(kind: Option<&str>, access: Access, asks: Asks) -> bool {
    !looks(kind)
        && match access {
            Access::Supervised => true,
            Access::AutoEdits => !changes_files(kind),
            Access::Auto => asks == Asks::Grok,
            Access::Full => false,
        }
}

/// The rules that "always allow this session" leaves start with this. An agent's process lasts
/// one turn here, so the app keeps them for the thread's later turns, as it does for Codex
/// (`codex::RULE`). A command is allowed by its exact words and a change by its files; for
/// Grok, whose one session-long answer is for all edits, changes are allowed as a kind.
pub(crate) const RULE: &str = "acp-";

/// Grok's only "always" answer that ends with the session ("Yes, allow all edits during this
/// session"); its others are kept for the whole project (the Electron app's `GrokAcpSupport`).
const GROK_EDITS_SESSION: &str = "allow-edits-session";

pub(super) fn rules_of(params: &Value, asks: Asks) -> Vec<String> {
    let call = &params["toolCall"];
    match call["kind"].as_str() {
        kind if changes_files(kind) && asks == Asks::Grok => vec![format!("{RULE}edits")],
        kind if changes_files(kind) => {
            let paths = call["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str());
            paths.filter(|path| !path.is_empty()).map(|path| format!("{RULE}file:{path}")).collect()
        }
        Some("execute") => command_of(call).map(|command| format!("{RULE}command:{command}")).into_iter().collect(),
        _ => vec![],
    }
}

/// The command of a tool call, where its input names one.
fn command_of(call: &Value) -> Option<String> {
    ["command", "CommandLine", "command_line", "commandLine"].iter().find_map(|key| match &call["rawInput"][*key] {
        Value::String(line) if !line.trim().is_empty() => Some(line.trim().to_owned()),
        Value::Array(parts) if !parts.is_empty() && parts.iter().all(Value::is_string) => Some(parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => None,
    })
}

/// The option of a request that an answer takes, if it has one for it.
fn option_of(params: &Value, decision: Decision, asks: Asks) -> Option<String> {
    let kind = match decision {
        Decision::Approve => "allow_once",
        Decision::ApproveForSession | Decision::AlwaysAllow => "allow_always",
        Decision::Decline => "reject_once",
        Decision::Cancel => return None,
    };
    let id = |o: &Value| o["optionId"].as_str().map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned);
    let lasts = |o: &Value| asks != Asks::Grok || decision != Decision::ApproveForSession || o["optionId"].as_str().map(str::trim) == Some(GROK_EDITS_SESSION);
    params["options"].as_array()?.iter().filter(|o| o["kind"] == kind && lasts(o)).find_map(id)
}

/// The answers a request can take, under the names the Electron app gives them for the agent
/// (`antigravityApprovalOptions`, `grokApprovalOptions`): only what the request has an option for.
fn offers_of(params: &Value, asks: Asks) -> Vec<Offer> {
    use Decision::{Approve, ApproveForSession, Cancel, Decline};
    let named = |decision: Decision, label: &str| option_of(params, decision, asks).map(|_| Offer { decision, label: label.to_owned(), warning: String::new() });
    let cancel = Some(Offer::of(Cancel));
    let offers = match asks {
        Asks::Plain => [cancel, named(Decline, Decline.label()), named(ApproveForSession, ApproveForSession.label()), named(Approve, Approve.label())],
        Asks::Grok => [cancel, named(Decline, Decline.label()), named(ApproveForSession, "Allow all edits this session"), named(Approve, Approve.label())],
        Asks::Antigravity => {
            let always = named(ApproveForSession, "Allow for this thread").map(|offer| Offer { warning: warning_of(params), ..offer });
            [named(Approve, "Allow once"), always, named(Decline, "Deny"), cancel]
        }
    };
    offers.into_iter().flatten().collect()
}

/// Antigravity marks "allow always" on shell and web tools with a warning of prompt injection
/// (`_meta["agy.security.warning"]`).
fn warning_of(params: &Value) -> String {
    let always = params["options"].as_array().into_iter().flatten().find(|o| o["kind"] == "allow_always");
    let warning = always.map(|o| &o["_meta"]["agy.security.warning"]);
    let words = |key: &str| warning.and_then(|w| w[key].as_str()).map(str::trim).filter(|s| !s.is_empty());
    words("message").or_else(|| words("title")).map(|s| short(s, 512)).unwrap_or_default()
}

/// A permission request as the user sees it.
pub(super) fn ask_of(params: &Value, rpc: &Value, asks: Asks) -> Ask {
    let call = &params["toolCall"];
    let kind = match call["kind"].as_str() {
        Some("read" | "search" | "fetch") => AskKind::FileRead,
        kind if changes_files(kind) => AskKind::FileChange,
        _ => AskKind::Command,
    };
    let id = call["toolCallId"].as_str().filter(|id| !id.is_empty()).map_or_else(|| format!("permission-{rpc}"), str::to_owned);
    Ask { id, kind, tool: tool_name(call), detail: whole(&asked_for(call), ASKED), offers: offers_of(params, asks), ..Default::default() }
}

/// What leave is asked for: a command; else what the agent calls it and, where that does not say
/// it already, the files, the address or the arguments as they are.
fn asked_for(call: &Value) -> String {
    let (kind, given) = (call["kind"].as_str(), &call["rawInput"]);
    if let Some(command) = command_of(call).filter(|_| kind == Some("execute")) {
        return command;
    }
    // A sub-agent does what it is told.
    if let Some(prompt) = given["prompt"].as_str().filter(|_| subs::starts(call)) {
        let title = given["description"].as_str().unwrap_or_default().trim();
        return [title, prompt.trim()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
    }
    let mut what: Vec<String> = vec![];
    if changes_files(kind) || kind == Some("fetch") {
        let paths = |list: &str| call[list].as_array().into_iter().flatten().filter_map(|part| part["path"].as_str());
        let named = ["path", "file_path", "filePath", "url"].iter().filter_map(|key| given[*key].as_str());
        for one in paths("locations").chain(paths("content")).chain(named).map(str::trim) {
            if !one.is_empty() && !what.iter().any(|known| known == one) {
                what.push(one.to_owned());
            }
        }
    }
    if what.is_empty() {
        what.push(match given.as_object() {
            // One argument needs no name: a query, a script.
            Some(all) if all.len() == 1 && let Some(only) = all.values().find_map(Value::as_str) => only.trim().to_owned(),
            Some(all) if !all.is_empty() => given.to_string(),
            _ => tool_output(call).trim().to_owned(),
        });
    }
    let title = match (call["title"].as_str().map(str::trim).unwrap_or_default(), kind) {
        ("", Some("delete")) => "Delete",
        ("", Some("move")) => "Move",
        // The bare name of a tool says no more than the request's heading.
        (title, Some("edit" | "fetch")) if !title.contains(char::is_whitespace) && !what[0].is_empty() => "",
        (title, _) => title,
    };
    let rest = what.iter().map(String::as_str).filter(|one| !title.contains(one));
    std::iter::once(title).filter(|title| !title.is_empty()).chain(rest).collect::<Vec<_>>().join("\n")
}

/// Antigravity's questions share the permission method: their choices are not approvals.
pub(super) fn is_question(params: &Value) -> bool {
    params["toolCall"]["toolCallId"].as_str().is_some_and(|id| id.starts_with("interaction_"))
}

/// What an option of a question is called.
fn choice_label(option: &Value) -> String {
    let name = option["name"].as_str().map(str::trim).filter(|name| !name.is_empty());
    short(name.or(option["optionId"].as_str()).unwrap_or_default(), 512)
}

/// A question that came as a permission request, with the request's options to pick from
/// (the Electron app's `extractAntigravityUserInputQuestion`). None when the options cannot be
/// told apart.
pub(super) fn question_of(params: &Value) -> Option<Ask> {
    let options = params["options"].as_array().filter(|options| !options.is_empty())?;
    let mut ids = HashSet::new();
    if !options.iter().all(|o| o["optionId"].as_str().is_some_and(|id| !id.trim().is_empty() && ids.insert(id))) {
        return None;
    }
    let id = params["toolCall"]["toolCallId"].as_str()?.to_owned();
    let asked = params["toolCall"]["title"].as_str().map(str::trim).filter(|title| !title.is_empty()).unwrap_or("Choose an option.");
    let question = Question {
        header: "Question".into(),
        question: asked.chars().take(8000).collect(),
        options: options.iter().map(|o| Choice { label: choice_label(o), description: String::new() }).collect(),
        multi: false,
        // The answer goes back as one of the request's options.
        choices_only: true,
    };
    Some(Ask { id, kind: AskKind::Questions, tool: "question".into(), questions: vec![question], ..Default::default() })
}

/// The result an answered request is settled with. `None`: a question answered with words that
/// are none of its options, which the agent could not take.
pub(super) fn outcome_of(pending: &Pending, answer: &Answer, asks: Asks) -> Option<Value> {
    if pending.ask.kind != AskKind::Questions {
        return Some(settled(option_of(&pending.params, answer.decision, asks)));
    }
    match pending.how {
        // No answer at all: the form was turned down.
        How::Form if answer.answers.is_empty() => return Some(form_refused()),
        How::Form => return Some(json!({"action": "accept", "content": form_content(&pending.params, &answer.answers)?})),
        How::Own(whose) => return own::answered(whose, &pending.params, &answer.answers),
        How::Option => {}
    }
    // No answer at all: the question was turned down.
    let Some((_, said)) = answer.answers.first() else { return Some(settled(None)) };
    let options: Vec<&Value> = pending.params["options"].as_array().into_iter().flatten().collect();
    let named: Vec<&Value> = options.iter().copied().filter(|o| choice_label(o) == said.trim()).collect();
    let picked = options.iter().copied().find(|o| o["optionId"].as_str() == Some(said.as_str())).or(match named.as_slice() {
        [one] => Some(*one),
        _ => None,
    })?;
    Some(settled(picked["optionId"].as_str().map(str::to_owned)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::played::{command_request, request};

    #[test]
    fn permissions_follow_the_access_level() {
        assert_eq!(pick_option(&request("execute", "t"), Access::Full).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("execute", "t"), Access::Auto).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("edit", "t"), Access::AutoEdits).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("execute", "t"), Access::AutoEdits).as_deref(), Some("r1"));
        assert_eq!(pick_option(&request("edit", "t"), Access::Supervised).as_deref(), Some("r1"));
        assert_eq!(pick_option(&request("delete", "t"), Access::AutoEdits).as_deref(), Some("a1"), "a deleted file is a changed file");
        // Supervised is "look, do not touch": looking is allowed.
        assert_eq!(pick_option(&request("read", "t"), Access::Supervised).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("search", "t"), Access::AutoEdits).as_deref(), Some("a1"));
        assert_eq!(pick_option(&request("execute", "interaction_1"), Access::Full), None, "a question is cancelled, not approved");
        let only_allow = json!({"toolCall":{"toolCallId":"t","kind":"edit"},"options":[{"optionId":"a1","kind":"allow_once"}]});
        assert_eq!(pick_option(&only_allow, Access::Supervised), None, "nothing to refuse with: cancel");
        assert_eq!(permission_outcome(&request("edit", "t"), Access::Full), json!({"outcome":{"outcome":"selected","optionId":"a1"}}));
        assert_eq!(permission_outcome(&request("edit", "interaction_x"), Access::Full), json!({"outcome":{"outcome":"cancelled"}}));
    }

    #[test]
    fn somebody_there_is_asked_as_the_access_level_says() {
        use Access::{Auto, AutoEdits, Full, Supervised};
        // The Electron app's table (`acpPermissionDisposition`, no sandbox of ours).
        for kind in ["execute", "edit", "delete", "move", "fetch", "other", "switch_mode"] {
            assert!(needs_user(Some(kind), Supervised, Asks::Plain), "{kind}");
            assert!(!needs_user(Some(kind), Auto, Asks::Plain) && !needs_user(Some(kind), Full, Asks::Grok), "{kind}");
        }
        assert!(needs_user(None, Supervised, Asks::Plain), "a tool of no kind is not known to be harmless");
        for kind in ["read", "search", "think"] {
            assert!([Supervised, AutoEdits, Auto, Full].iter().all(|a| !needs_user(Some(kind), *a, Asks::Grok)), "looking never asks: {kind}");
        }
        // Auto-accept edits: changes to files go through, the rest asks.
        assert!(!needs_user(Some("edit"), AutoEdits, Asks::Plain) && !needs_user(Some("move"), AutoEdits, Asks::Plain));
        assert!(needs_user(Some("execute"), AutoEdits, Asks::Plain) && needs_user(Some("fetch"), AutoEdits, Asks::Plain));
        // Grok under Auto asks only what its own check refused: that is the user's.
        assert!(needs_user(Some("execute"), Auto, Asks::Grok) && needs_user(Some("edit"), Auto, Asks::Grok));
    }

    #[test]
    fn a_request_says_all_that_leave_is_asked_for() {
        let asked = |call: Value| ask_of(&json!({"toolCall": call}), &json!(1), Asks::Plain).detail;
        let script = format!("cat > run.sh <<'E'\n{}\nE\nsh run.sh", "echo tide\n".repeat(200));
        assert_eq!(asked(json!({"kind":"execute","title":"Execute a script","rawInput":{"command":script}})), script);
        assert_eq!(asked(json!({"kind":"execute","rawInput":{"command":["git","push"]}})), "git push");
        // A command that is told without its words.
        assert_eq!(asked(json!({"kind":"execute","title":"Write probe file","content":[{"type":"content","content":{"type":"text","text":"Write .probe.txt"}}]})), "Write probe file\nWrite .probe.txt");
        // Changes to files: how the agent calls them, and each file it did not name there.
        assert_eq!(asked(json!({"kind":"edit","title":"Write `/p/a.txt`","rawInput":{"variant":"Write","file_path":"/p/a.txt","content":"x"}})), "Write `/p/a.txt`");
        assert_eq!(asked(json!({"kind":"edit","title":"edit","locations":[{"path":"/p/a.rs"},{"path":"/p/b.rs"}],"rawInput":{"filePath":"/p/a.rs"}})), "/p/a.rs\n/p/b.rs");
        assert_eq!(asked(json!({"kind":"edit","title":"patch","content":[{"type":"diff","path":"/p/c.rs","newText":"x"}]})), "/p/c.rs");
        assert_eq!(asked(json!({"kind":"delete","locations":[{"path":"/p/a.rs"}]})), "Delete\n/p/a.rs", "it is not taken for an edit");
        assert_eq!(asked(json!({"kind":"move","title":"move","rawInput":{"from":"a","to":"b"}})), r#"move
{"from":"a","to":"b"}"#);
        assert_eq!(asked(json!({"kind":"fetch","title":"webfetch","rawInput":{"url":"https://example.com/a","format":"text"}})), "https://example.com/a");
        // Any other tool by its name, with all it is given.
        assert_eq!(asked(json!({"kind":"other","title":"Look at the tides","rawInput":{"prompt":"Run 'sleep 20'.","description":"Look at the tides"}})), r#"Look at the tides
{"description":"Look at the tides","prompt":"Run 'sleep 20'."}"#);
        // A sub-agent by what it is told to do.
        assert_eq!(asked(json!({"kind":"other","title":"Look at the tides","rawInput":{"variant":"Task","prompt":"Read tide.log.\nCount its lines.","description":"Look at the tides"}})), "Look at the tides\nRead tide.log.\nCount its lines.");
        assert_eq!(asked(json!({"kind":"other","title":"ssh_run","rawInput":{"command":"reboot","host":"prod"}})), r#"ssh_run
{"command":"reboot","host":"prod"}"#);
        assert_eq!(asked(json!({"kind":"other","title":"execute","rawInput":{"code":"print(1)\nprint(2)"}})), "execute\nprint(1)\nprint(2)");
        assert_eq!((asked(json!({"kind":"other","title":"todo"})), asked(json!({}))), ("todo".to_owned(), String::new()));
    }

    #[test]
    fn the_answers_offered_are_those_the_agent_can_take() {
        let labels = |params: &Value, asks: Asks| offers_of(params, asks).into_iter().map(|o| o.label).collect::<Vec<_>>();
        assert_eq!(labels(&command_request(), Asks::Plain), ["Cancel", "Decline", "Always allow this session", "Approve"]);
        let once = json!({"toolCall":{"toolCallId":"t","kind":"execute"},"options":[{"optionId":"a1","kind":"allow_once"},{"optionId":" ","kind":"reject_once"}]});
        assert_eq!(labels(&once, Asks::Plain), ["Cancel", "Approve"], "an option without a name of its own cannot be taken");
        // Grok keeps its "always" for a command with the project: only its session-long answer is offered.
        assert_eq!(labels(&command_request(), Asks::Grok), ["Cancel", "Decline", "Approve"]);
        let edit = json!({"toolCall":{"toolCallId":"t","kind":"edit","locations":[{"path":"/p/a.rs"}]},"options":[
            {"optionId":"allow-once","kind":"allow_once"},{"optionId":"allow-edits-session","kind":"allow_always"},{"optionId":"reject-once","kind":"reject_once"}]});
        assert_eq!(labels(&edit, Asks::Grok), ["Cancel", "Decline", "Allow all edits this session", "Approve"]);
        assert_eq!(option_of(&edit, Decision::ApproveForSession, Asks::Grok).as_deref(), Some("allow-edits-session"));
        assert_eq!((rules_of(&edit, Asks::Grok), rules_of(&edit, Asks::Plain)), (vec!["acp-edits".to_owned()], vec!["acp-file:/p/a.rs".to_owned()]));
        // Antigravity's names, and its warning on "always".
        let mut agy = command_request();
        agy["options"][1]["_meta"] = json!({"agy.security.warning": {"title": "Careful", "message": " This command could be a prompt injection. "}});
        let offers = offers_of(&agy, Asks::Antigravity);
        assert_eq!(offers.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Allow once", "Allow for this thread", "Deny", "Cancel"]);
        assert_eq!(offers[1].warning, "This command could be a prompt injection.");
        assert!(offers[0].warning.is_empty());
        // A command is known by its words, however the agent names them; one that names none leaves no rule.
        let argv = json!({"toolCall":{"kind":"execute","rawInput":{"command":["git","push"]}}});
        assert_eq!(rules_of(&argv, Asks::Plain), ["acp-command:git push"]);
        assert!(rules_of(&json!({"toolCall":{"kind":"execute","title":"Run something"}}), Asks::Plain).is_empty());
        assert!(rules_of(&json!({"toolCall":{"kind":"edit"}}), Asks::Plain).is_empty());
    }
}
