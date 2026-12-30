//! Claude Code: `claude -p --output-format stream-json`. A turn starts the program, which goes on
//! with `--resume <session>`, or from an earlier point of one in a copy of it
//! (`--resume-session-at`, `--fork-session`; see `marks.rs`). The program leaves with the turn,
//! or stays for what it has going in the background and takes the prompts to come (`talk.rs`).
//! What the user says while it works goes into its turn, and one that is stopped is told so
//! (`program.rs`).
//!
//! Where somebody can answer, the CLI puts what it needs from the user to us
//! (`--permission-prompt-tool stdio`, the way the Claude Agent SDK's `canUseTool` gets it):
//! a `control_request` line on its stdout, answered by a `control_response` line on its
//! stdin. That is leave to use a tool in the access modes that ask first, and in every mode
//! the questions of its `AskUserQuestion` tool and the plan its `ExitPlanMode` tool hands in:
//! the plan is kept for the user to read, and the agent is told to stop there. The shapes are the SDK's
//! (`SDKControlPermissionRequest`, `PermissionResult`), the answers the Electron app's
//! (`permissionResultFromDecision`, `claudeSdkUserInputAnswers`). Nothing else is needed for
//! it: the CLI's own description of its input says that "initialize is optional", and that
//! "closing the stream tells the CLI to finish the current turn and exit".

mod owed;
mod program;
mod talk;
mod tasks;

use self::program::Program;
use self::talk::Talk;
use super::leaving::{Held, SESSION_LIMIT};
use super::{ASKED, AgentEvent, Ask, AskKind, Choice, Decision, GIVEN, Inbox, Once, Prompt, Question, SubState, TurnRequest, session_gone, short, whole};
use crate::catalog::Access;
use crate::compaction::Compaction;
use crate::marks::Point;
use crate::model::SubStatus;
use anyhow::{Context, Result};
use serde_json::Value;
use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

pub fn args(req: &TurnRequest) -> Vec<OsString> {
    let mut a: Vec<OsString> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-mode",
    ]
    .iter()
    .map(Into::into)
    .collect();
    a.push(mode_of(req).into());
    if let Some(m) = &req.model {
        a.extend(["--model".into(), m.into()]);
    }
    let level = req.effort.as_deref().unwrap_or(crate::catalog::DEFAULT_LEVEL);
    if let Some(e) = crate::catalog::effort_args(req.provider, level).0 {
        a.extend(["--effort".into(), e.into()]);
    }
    if let Some(from) = &req.from {
        // In a copy of the session: with it alone, that would go on from there itself.
        a.extend(["--resume".into(), from.session.clone().into(), format!("--resume-session-at={}", from.last).into(), "--fork-session".into()]);
    } else if let Some(s) = &req.session_id {
        a.extend(["--resume".into(), s.into()]);
    }
    if !req.attachments.is_empty() || later_files(req) {
        // The copies live outside the project; let the agent read them.
        a.extend(["--add-dir".into(), crate::attachment::dir().into()]);
    }
    if let Some(file) = &req.mcp {
        a.extend(["--mcp-config".into(), file.into()]);
    }
    // A thread can change agents: what Codex was allowed there has words of its own.
    let allowed: Vec<&str> = req.allowed.iter().map(String::as_str).filter(|rule| !super::own_rule(rule)).collect();
    if asks(req.access) && !allowed.is_empty() {
        a.extend(["--allowedTools".into(), allowed.join(",").into()]);
    }
    if req.two_way() {
        a.extend(["--permission-prompt-tool".into(), "stdio".into()]);
    }
    if in_messages(req) {
        a.extend(["--input-format".into(), "stream-json".into()]);
    }
    if req.once != Once::No {
        a.push("--no-session-persistence".into());
    }
    if req.once == Once::Words {
        // The prompt may hold the names of skills and tools: they are nothing to act on.
        a.extend(["--tools", "", "--disable-slash-commands", "--strict-mcp-config", "--settings", NO_HOOKS].map(Into::into));
    }
    a
}

/// Settings under which the user's own programs do not run at Claude Code's events.
const NO_HOOKS: &str = r#"{"disableAllHooks":true}"#;

/// The permission mode a turn begins in. Plan mode takes the place of the access mode's own,
/// whichever that is (the Electron app's `permissionModeForClaudeRuntimePolicy`). What the user is
/// asked stays as the access says.
fn mode_of(req: &TurnRequest) -> &'static str {
    if req.plan { "plan" } else { req.access.claude_mode() }
}

/// Files can come with something that is said to the program once it runs.
fn later_files(req: &TurnRequest) -> bool {
    req.two_way() && req.remote.is_none() && (req.steers.is_some() || req.next.is_some())
}

/// The prompt goes in as a message with parts, not as plain text.
fn in_messages(req: &TurnRequest) -> bool {
    req.two_way() || req.command.is_some() || req.attachments.iter().any(|x| x.inline_image())
}

/// The access modes in which the user is asked before Claude Code acts. Under Auto that is
/// only what its own check of an action did not clear. Under full access nothing is asked: what
/// the CLI still puts to us there is allowed at once, as the Electron app does it.
pub fn asks(access: Access) -> bool {
    access != Access::Full
}

/// The tool Claude Code puts questions to the user with.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// The tool Claude Code hands in a plan with, to leave plan mode and build.
const PLAN_TOOL: &str = "ExitPlanMode";

/// What the agent is told when its plan cannot be shown.
const NO_PLAN: &str = "The plan could not be read. Give your plan in your reply instead, and end your turn there.";

/// The plan in the input of an `ExitPlanMode` call (`claudeProposedPlan`).
pub fn plan_of(input: &Value) -> Option<String> {
    input["plan"].as_str().map(str::trim).filter(|plan| !plan.is_empty()).map(str::to_owned)
}

/// A line of the CLI that is about the conversation between it and us, not part of the turn.
#[derive(Debug, PartialEq)]
pub enum Control {
    /// May the agent use this tool? The request stays open under `id` until it is answered.
    Ask { id: String },
    /// The CLI no longer waits for the answer to the request under this id.
    Cancel { id: String },
    /// A request we have no answer to.
    Other { id: String, subtype: String },
}

pub fn control(v: &Value) -> Option<Control> {
    let id = || v["request_id"].as_str().map(str::to_owned);
    match v["type"].as_str()? {
        "control_request" => Some(match v["request"]["subtype"].as_str() {
            Some("can_use_tool") => Control::Ask { id: id()? },
            other => Control::Other { id: id()?, subtype: other.unwrap_or("unknown").to_owned() },
        }),
        "control_cancel_request" => Some(Control::Cancel { id: id()? }),
        _ => None,
    }
}

/// What a `can_use_tool` request asks, for the user to read.
pub fn ask_of(id: &str, request: &Value) -> Ask {
    let tool = str_of(&request["tool_name"]);
    let input = &request["input"];
    let helper = request["agent_id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned);
    if tool == QUESTION_TOOL {
        let questions = questions_of(input);
        let detail = questions.first().map(|q| q.question.clone()).unwrap_or_default();
        return Ask { id: id.to_owned(), kind: AskKind::Questions, tool, helper, detail, questions, ..Default::default() };
    }
    // The thing itself: the command, the file, or the arguments as they are. What an argument
    // of an MCP server's tool stands for, only its name can tell.
    let subject = ["command", "cmd", "script", "file_path", "path", "filename", "fileName"].iter().filter(|_| !tool.starts_with("mcp__")).find_map(|k| input[*k].as_str()).map(str::to_owned);
    let what = subject.clone().unwrap_or_else(|| format!("{tool}: {input}"));
    // What the CLI says of it, over the thing itself unless it names it already.
    let said = ["title", "description", "decision_reason"].iter().find_map(|k| request[*k].as_str().map(str::trim).filter(|s| !s.is_empty()));
    let detail = match said {
        Some(said) if subject.as_deref().is_some_and(|s| said.contains(s)) => said.to_owned(),
        Some(said) => format!("{said}\n{what}"),
        None => what,
    };
    Ask { id: id.to_owned(), kind: kind_of(&tool), tool, helper, detail: whole(&detail, ASKED), ..Default::default() }
}

/// The questions in the input of an `AskUserQuestion` call (`claudeUserInputQuestions`): a
/// question without words is left out, as is an option without a label; a question without a
/// header is "Question N".
pub fn questions_of(input: &Value) -> Vec<Question> {
    let words = |v: &Value| v.as_str().map(str::trim).unwrap_or_default().to_owned();
    let list = input["questions"].as_array().into_iter().flatten().enumerate();
    list.filter_map(|(i, q)| {
        let question = words(&q["question"]);
        let header = Some(words(&q["header"])).filter(|h| !h.is_empty()).unwrap_or_else(|| format!("Question {}", i + 1));
        let options = q["options"].as_array().into_iter().flatten();
        let options = options.map(|o| Choice { label: words(&o["label"]), description: words(&o["description"]) }).filter(|o| !o.label.is_empty()).collect();
        (!question.is_empty()).then_some(Question { header, question, options, multi: q["multiSelect"] == true, choices_only: false })
    })
    .collect()
}

/// What kind of leave a tool needs (`classifyClaudeNativeTool`).
fn kind_of(tool: &str) -> AskKind {
    let name: String = tool.chars().filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-')).flat_map(char::to_lowercase).collect();
    match name.as_str() {
        "edit" | "multiedit" | "notebookedit" | "write" => AskKind::FileChange,
        "glob" | "grep" | "ls" | "read" => AskKind::FileRead,
        _ => AskKind::Command,
    }
}

/// The rules that allow the like of this request from now on, as `--allowedTools` takes them:
/// what the CLI itself suggests, or the whole tool.
pub fn allowed_rules(request: &Value) -> Vec<String> {
    let suggested = request["permission_suggestions"].as_array().into_iter().flatten().filter(|s| s["type"] == "addRules" && s["behavior"] == "allow");
    let rules: Vec<String> = suggested
        .flat_map(|s| s["rules"].as_array().into_iter().flatten())
        .filter_map(|r| {
            let tool = r["toolName"].as_str().filter(|t| !t.is_empty())?;
            Some(match r["ruleContent"].as_str().filter(|c| !c.is_empty()) {
                Some(content) => format!("{tool}({content})"),
                None => tool.to_owned(),
            })
        })
        .collect();
    if rules.is_empty() { request["tool_name"].as_str().map(str::to_owned).into_iter().collect() } else { rules }
}

/// The line that answers a `can_use_tool` request.
pub fn permission_response(id: &str, request: &Value, decision: Decision) -> String {
    let result = match decision {
        Decision::Approve | Decision::ApproveForSession | Decision::AlwaysAllow => {
            let session = decision != Decision::Approve;
            let mut allow = serde_json::json!({
                "behavior": "allow",
                "updatedInput": request["input"],
                "toolUseID": request["tool_use_id"],
                "decisionClassification": if session { "user_permanent" } else { "user_temporary" },
            });
            if session {
                // What the CLI suggested, for this session only; without a suggestion, the tool.
                let mut updates: Vec<Value> = request["permission_suggestions"].as_array().cloned().unwrap_or_default();
                for u in &mut updates {
                    u["destination"] = "session".into();
                }
                if updates.is_empty() {
                    updates.push(serde_json::json!({"type": "addRules", "rules": [{"toolName": request["tool_name"]}], "behavior": "allow", "destination": "session"}));
                }
                allow["updatedPermissions"] = updates.into();
            }
            allow
        }
        Decision::Decline | Decision::Cancel => {
            let cancel = decision == Decision::Cancel;
            let mut deny = serde_json::json!({
                "behavior": "deny",
                "message": if cancel { "User cancelled tool execution." } else { "User declined tool execution." },
                "toolUseID": request["tool_use_id"],
                "decisionClassification": "user_reject",
            });
            if cancel {
                deny["interrupt"] = true.into();
            }
            deny
        }
    };
    let mut line = serde_json::json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": result}}).to_string();
    line.push('\n');
    line
}

/// The line that answers the questions of an `AskUserQuestion` call: the tool goes on with
/// its questions and, under each question's text, the user's answer.
pub fn answers_response(id: &str, request: &Value, answers: &[(String, String)]) -> String {
    let answers: serde_json::Map<String, Value> = answers.iter().map(|(question, answer)| (question.clone(), answer.as_str().into())).collect();
    let allow = serde_json::json!({
        "behavior": "allow",
        "updatedInput": {"questions": request["input"]["questions"], "answers": answers},
        "toolUseID": request["tool_use_id"],
    });
    let mut line = serde_json::json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": allow}}).to_string();
    line.push('\n');
    line
}

/// The line that lets a tool go on unasked, in an access mode that does not ask.
pub fn allow_response(id: &str, request: &Value) -> String {
    let allow = serde_json::json!({"behavior": "allow", "updatedInput": request["input"], "toolUseID": request["tool_use_id"]});
    let mut line = serde_json::json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": allow}}).to_string();
    line.push('\n');
    line
}

/// What the agent is told when its questions cannot be shown.
const NO_QUESTIONS: &str = "The questions could not be read. Ask the user in your reply instead, and end your turn there.";

/// The line that refuses a `can_use_tool` request for a reason of ours.
pub fn refusal(id: &str, request: &Value, why: &str) -> String {
    let deny = serde_json::json!({"behavior": "deny", "message": why, "toolUseID": request["tool_use_id"]});
    let mut line = serde_json::json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": deny}}).to_string();
    line.push('\n');
    line
}

/// The line that says we have no answer to a request, so that the CLI does not wait for one.
pub fn error_response(id: &str, why: &str) -> String {
    let mut line = serde_json::json!({"type": "control_response", "response": {"subtype": "error", "request_id": id, "error": why}}).to_string();
    line.push('\n');
    line
}

/// What the user says, and the command to run behind it, as Claude Code gets them. Every
/// attachment is named by its path (the agent can open it).
fn words(req: &TurnRequest, said: &Prompt) -> (String, Option<String>) {
    let last = crate::attachment::prompt_with_paths(said.command.as_deref().unwrap_or(&said.text), &said.attachments);
    let (text, command) = if said.command.is_some() { (said.text.clone(), Some(last)) } else { (last, None) };
    // A keyword level (ultrathink, ultracode) is a word at the start of the prompt. In front of
    // "/compact" it would make that a prompt like any other.
    let level = req.effort.as_deref().filter(|_| !crate::compaction::asked(&said.text, said.attachments.len()));
    match level.and_then(|level| crate::catalog::effort_args(req.provider, level).1) {
        Some(keyword) => (format!("{keyword}\n\n{text}"), command),
        None => (text, command),
    }
}

fn message(req: &TurnRequest, said: &Prompt) -> Result<Value> {
    let (text, command) = words(req, said);
    user_message(&text, command.as_deref(), &said.attachments)
}

/// A user message in `--input-format stream-json`: images, then the text. A command is the last
/// of its texts, as Claude Code runs it nowhere else; what is said before it comes first.
pub fn user_message(text: &str, command: Option<&str>, attachments: &[crate::attachment::Attachment]) -> Result<Value> {
    let mut content: Vec<Value> = vec![];
    if command.is_some() && !text.trim().is_empty() {
        content.push(serde_json::json!({"type": "text", "text": text}));
    }
    for a in attachments.iter().filter(|a| a.inline_image()) {
        content.push(serde_json::json!({
            "type": "image",
            "source": {"type": "base64", "media_type": a.mime, "data": a.base64()?},
        }));
    }
    content.push(serde_json::json!({"type": "text", "text": command.unwrap_or(text)}));
    Ok(serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": content},
        "parent_tool_use_id": null,
    }))
}

/// The agent ended in failure before the turn began: nothing of it has happened.
#[derive(Debug)]
struct Unheard {
    why: String,
    /// It wrote no line at all.
    silent: bool,
}

impl std::fmt::Display for Unheard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Unheard {}

pub async fn run(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let mut other: Option<TurnRequest> = None;
    loop {
        let now = other.as_ref().unwrap_or(req);
        let went = turn(now, tx).await;
        match went.as_ref().err().and_then(|e| e.downcast_ref::<Unheard>()).and_then(|e| instead(now, e)) {
            Some(next) => other = Some(next),
            None => return went,
        }
    }
}

/// Another way for a turn that could not begin.
fn instead(req: &TurnRequest, failed: &Unheard) -> Option<TurnRequest> {
    // Its session is gone, or has no such point: one from before a compaction is out of reach.
    // A new session is told the talk.
    if (req.from.is_some() || session_gone(&failed.why))
        && let Some(anew) = req.begun_anew()
    {
        return Some(anew);
    }
    // A Claude Code that does not take the two-way flags ends before it says anything. The turn
    // is then started the plain way: it works, without questions and approvals, and nothing can
    // be said to it. What was said to it in this moment goes along.
    (failed.silent && req.two_way()).then(|| {
        let mut plain = TurnRequest { answers: None, steers: None, next: None, ..req.clone() };
        for said in [&req.steers, &req.next].into_iter().flatten().flat_map(Inbox::close) {
            plain.prompt = format!("{}\n\n{}", plain.prompt, said.text);
            plain.attachments.extend(said.attachments);
        }
        plain
    })
}

/// Whether a turn began: `init` opens it. Without the session it is to go on with, Claude Code
/// ends with a result ahead of that.
#[derive(Default)]
struct Start {
    begun: bool,
    refused: Option<String>,
}

impl Start {
    /// `false`: the line says that there will be no turn, and belongs to none.
    fn goes_on(&mut self, v: &Value) -> bool {
        self.begun |= v["type"] == "system" && v["subtype"] == "init";
        if !self.begun && v["type"] == "result" && v["is_error"] == true {
            self.refused = Some(failure(v));
        }
        self.refused.is_none()
    }
}

/// Why a turn failed, from its result.
fn failure(v: &Value) -> String {
    // What is in square brackets there is for Claude Code's makers (`resultUserFacingError`).
    let listed = || v["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|e| !e.starts_with("[ede_diagnostic]"));
    v["result"].as_str().or_else(listed).unwrap_or("the turn failed").to_owned()
}

/// How long the last words of a program that has ended may take to arrive.
const LAST_WORDS: Duration = Duration::from_secs(3);

async fn turn(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>) -> Result<()> {
    let program = super::program(req)
        .context("`claude` was not found on PATH. Install Claude Code first.")?;
    let held = Held::new();
    if let Some(session) = req.from.as_ref().map(|from| &from.session).or(req.session_id.as_ref()) {
        // The program of a turn that was stopped may still write to it.
        held.alone_in(session, SESSION_LIMIT).await;
    }
    if later_files(req) {
        let _ = std::fs::create_dir_all(crate::attachment::dir());
    }
    drive(req, tx, held, super::spawn_command(req, &program, &args(req), &[])?).await
}

/// Starts the program and talks with it until it has left.
async fn drive(req: &TurnRequest, tx: &UnboundedSender<AgentEvent>, held: Held, mut cmd: tokio::process::Command) -> Result<()> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start claude")?;
    let mut stderr = child.stderr.take().context("no stderr")?;
    let errors = tokio::spawn(async move {
        let mut s = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut stderr, &mut s).await.ok();
        s
    });
    // Dropped while it is still there, it is seen off.
    let mut program = Program::new(child, held)?;
    // The program starts while the prompt may still have to wait.
    req.ready().await;

    let Program { child: Some(child), lines: Some(lines), input, held: Some(held) } = &mut program else { unreachable!("it was just started") };
    let mut talk = Talk::new(req, tx, held, input);
    // The prompt goes over stdin so it can never be mistaken for a flag. The end of the input is
    // the end of the prompt, unless answers or more prompts can follow.
    let first = Prompt { text: req.prompt.clone(), command: req.command.clone(), attachments: req.attachments.clone(), ..Default::default() };
    if req.two_way() {
        if !talk.prompt(&first) {
            talk.close();
        }
    } else if in_messages(req) {
        talk.only(format!("{}\n", message(req, &first)?));
    } else {
        talk.only(words(req, &first).0);
    }
    tokio::select! {
        ended = talk.run(lines) => ended?,
        // What it started can hold its output open when it is gone itself.
        () = async { let _ = child.wait().await; tokio::time::sleep(LAST_WORDS).await } => {}
    }
    talk.close();
    let status = child.wait().await?;
    let Talk { start, heard, failed, written, .. } = talk;
    program.child = None;

    if let Some(why) = start.refused {
        return Err(Unheard { why, silent: false }.into());
    }
    if !status.success() && !failed {
        let stderr = tokio::time::timeout(LAST_WORDS, errors).await.ok().and_then(Result::ok).unwrap_or_default();
        let why = format!("claude exited with {status}: {}", short(&stderr, 400));
        if !start.begun {
            return Err(Unheard { why, silent: !heard }.into());
        }
        anyhow::bail!(why);
    }
    // One that ended well, and at once, may not have taken the prompt at all.
    if let Some(written) = written.filter(|_| !start.begun)
        && let Ok(Ok(Err(e))) = tokio::time::timeout(LAST_WORDS, written).await
    {
        return Err(e).context("claude did not take the prompt");
    }
    Ok(())
}

/// Which words of the reply are told already. They come piece by piece as the model writes them.
/// What Claude Code answers itself (`/usage`, `/context`) comes whole, or only with the turn's
/// result; so does a reply when it could not be streamed.
#[derive(Default)]
struct Words {
    /// Since the last whole message, and since the last result.
    streamed: bool,
    any: bool,
}

impl Words {
    /// The words that this line has and none before it had.
    fn untold(&mut self, v: &Value) -> Option<String> {
        if v["parent_tool_use_id"].is_string() {
            return None;
        }
        match v["type"].as_str()? {
            "stream_event" => {
                self.streamed |= v["event"]["delta"]["type"] == "text_delta";
                self.any |= self.streamed;
                None
            }
            // An error is told with the result.
            "assistant" if v["error"].is_null() => {
                let blocks = v["message"]["content"].as_array()?.iter().filter(|b| b["type"] == "text");
                let whole = blocks.map(|b| str_of(&b["text"])).collect::<Vec<_>>().join("\n\n");
                if whole.trim().is_empty() {
                    return None;
                }
                self.any = true;
                (!std::mem::take(&mut self.streamed)).then_some(whole)
            }
            "result" => {
                let told = std::mem::take(self).any;
                let whole = v["result"].as_str().filter(|_| !told && v["is_error"] != true)?;
                let whole = whole.replace("<local-command-stdout>", "").replace("</local-command-stdout>", "");
                Some(whole.trim().to_owned()).filter(|whole| !whole.is_empty())
            }
            _ => None,
        }
    }
}

/// Asks for the commands it has in `folder`, or without one for those it has everywhere. They
/// come with the answer to `initialize`, the request that opens a talk (the Electron app's
/// `probeClaudeCapabilities`). No prompt follows it, so the model is not asked for anything; and
/// nothing is started that belongs to a talk: hooks, MCP servers, an editor.
pub async fn fetch_commands(program: &Path, folder: Option<&Path>) -> Result<Vec<crate::commands::Command>> {
    let mut child = crate::platform::acmd(program)
        .args(ask_args(folder.is_some()))
        .env("PATH", crate::sandbox::path_for(program))
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
        .env("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1")
        .env_remove("FORCE_CODE_TERMINAL")
        .current_dir(folder.map_or_else(std::env::temp_dir, Path::to_owned))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("could not start claude")?;
    let mut stdin = child.stdin.take().context("no stdin")?;
    const ID: &str = "polaris-commands";
    let line = serde_json::json!({"type": "control_request", "request_id": ID, "request": {"subtype": "initialize"}});
    stdin.write_all(format!("{line}\n").as_bytes()).await?;
    stdin.flush().await?;
    let mut lines = BufReader::new(child.stdout.take().context("no stdout")?).lines();
    let mut found = None;
    while let Some(line) = lines.next_line().await? {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let answer = &v["response"];
        if v["type"] == "control_response" && answer["request_id"] == ID {
            anyhow::ensure!(answer["subtype"] == "success", "{}", short(answer["error"].as_str().unwrap_or("claude refused"), 400));
            found = Some(crate::commands::listed(&answer["response"]["commands"]));
            break;
        }
    }
    // Without more to read it ends by itself.
    drop(stdin);
    if tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    found.context("claude ended without an answer")
}

fn ask_args(in_folder: bool) -> Vec<&'static str> {
    let mut a = vec!["-p", "--output-format", "stream-json", "--verbose", "--input-format", "stream-json", "--no-session-persistence", "--strict-mcp-config", "--settings", NO_HOOKS];
    a.push(if in_folder { "--setting-sources=user,project,local" } else { "--setting-sources=user" });
    a
}

/// What the turns of one program cost. Its results say what all of them have cost so far.
#[derive(Default)]
struct Costs {
    /// Money, and the tokens that went in and came out.
    models: std::collections::HashMap<String, (f64, u64, u64)>,
    all: f64,
}

impl Costs {
    /// What was spent since the result before `v`.
    fn since(&mut self, v: &Value) -> Vec<AgentEvent> {
        let all = v["total_cost_usd"].as_f64();
        let before = all.map_or(0.0, |all| std::mem::replace(&mut self.all, all));
        let Some(models) = v["modelUsage"].as_object().filter(|m| !m.is_empty()) else {
            // With less than before, it began to count anew.
            let cost_usd = |all: f64| if all < before { all } else { all - before };
            let tokens = |key: &str| v["usage"][key].as_u64().unwrap_or(0);
            return all.map(|all| AgentEvent::Cost { model: "claude".into(), cost_usd: cost_usd(all), input_tokens: tokens("input_tokens"), output_tokens: tokens("output_tokens") }).into_iter().collect();
        };
        let mut out = vec![];
        for (model, u) in models {
            let now = (u["costUSD"].as_f64().unwrap_or(0.0), u["inputTokens"].as_u64().unwrap_or(0), u["outputTokens"].as_u64().unwrap_or(0));
            let before = self.models.insert(model.clone(), now);
            if before == Some(now) {
                continue;
            }
            let before = before.filter(|b| b.0 <= now.0 && b.1 <= now.1 && b.2 <= now.2).unwrap_or_default();
            out.push(AgentEvent::Cost { model: model.clone(), cost_usd: now.0 - before.0, input_tokens: now.1 - before.1, output_tokens: now.2 - before.2 });
        }
        out
    }
}

/// Turns one stream-json line into events. Text and thinking come from the
/// partial-message deltas; complete `assistant` messages only add tool calls.
pub fn parse_line(line: &str) -> Vec<AgentEvent> {
    serde_json::from_str::<Value>(line).map(|v| parse(&v, &mut Costs::default())).unwrap_or_default()
}

/// [`parse_line`] for a line that was read already. `costs`: those of the results before it.
fn parse(v: &Value, costs: &mut Costs) -> Vec<AgentEvent> {
    let mut out = vec![];
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => {
            if let Some(id) = v["session_id"].as_str() {
                out.push(AgentEvent::Session(id.to_owned()));
            }
            let commands = crate::commands::listed(&v["slash_commands"]);
            if !commands.is_empty() {
                out.push(AgentEvent::Commands(commands));
            }
            if let Some(m) = v["model"].as_str() {
                out.push(AgentEvent::Model(m.to_owned()));
            }
        }
        Some("result") if v["is_error"].as_bool() != Some(true) => {
            if let Some(window) = v["modelUsage"].as_object().into_iter().flatten().filter_map(|(_, u)| u["contextWindow"].as_u64()).max() {
                out.push(AgentEvent::Context { used: None, window: Some(window) });
            }
            out.extend(costs.since(v));
        }
        Some("system") if v["subtype"] == "status" => match (v["status"].as_str(), v["compact_result"].as_str()) {
            (Some("compacting"), _) => out.push(AgentEvent::Compaction(Compaction::Running)),
            // One that went well is told by its boundary, with the tokens.
            (_, Some("failed")) => out.push(AgentEvent::Compaction(Compaction::Failed)),
            _ => {}
        },
        Some("system") if v["subtype"] == "compact_boundary" => {
            let tokens = |key: &str| v["compact_metadata"][key].as_u64().filter(|n| *n > 0);
            let after = tokens("post_tokens");
            if after.is_some() {
                out.push(AgentEvent::Context { used: after, window: None });
            }
            out.push(AgentEvent::Compaction(Compaction::Done { before: tokens("pre_tokens"), after }));
        }
        // A subagent's words as they come are not the reply's: its whole messages follow.
        Some("stream_event") if v["parent_tool_use_id"].is_string() => {}
        Some("system") if matches!(v["subtype"].as_str(), Some("task_started" | "task_progress" | "task_notification")) => {
            // The life of a subagent (`local_agent`), told under the tool call that started it.
            let text = |key: &str| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            if let Some(id) = text("tool_use_id").filter(|_| v["task_type"].is_null() || v["task_type"] == "local_agent") {
                let state = match v["subtype"].as_str() {
                    Some("task_started") => SubState {
                        task: text("task_id"),
                        title: text("description"),
                        kind: text("subagent_type"),
                        prompt: text("prompt"),
                        status: Some(SubStatus::Running),
                        background: v["is_backgrounded"].as_bool().unwrap_or(false),
                        ..Default::default()
                    },
                    Some("task_progress") => SubState { task: text("task_id"), doing: text("description"), tokens: v["usage"]["total_tokens"].as_u64(), ..Default::default() },
                    _ => SubState {
                        task: text("task_id"),
                        status: Some(match v["status"].as_str() {
                            Some("completed") => SubStatus::Completed,
                            Some("failed") => SubStatus::Failed,
                            _ => SubStatus::Stopped,
                        }),
                        ..Default::default()
                    },
                };
                out.push(AgentEvent::SubState { id, state });
            }
        }
        Some("stream_event") => {
            let d = &v["event"]["delta"];
            match v["event"]["type"].as_str() {
                Some("content_block_delta") => match d["type"].as_str() {
                    Some("text_delta") => out.push(AgentEvent::Text(str_of(&d["text"]))),
                    Some("thinking_delta") => out.push(AgentEvent::Thinking(str_of(&d["thinking"]))),
                    _ => {}
                },
                // A block is complete. The call that may follow a text is told only once the
                // model has written all of its input (a whole file, say), so the text's last
                // paragraph would wait that long without this. It does not say which kind of
                // block ended, and need not: only a text that is being written takes note.
                Some("content_block_stop") => out.push(AgentEvent::Said),
                _ => {}
            }
        }
        Some("assistant") => {
            // How full the context is after this message. Subagents have their own context: skip them.
            let u = &v["message"]["usage"];
            if v["parent_tool_use_id"].is_null() && u.is_object() {
                let used = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"].iter().map(|k| u[*k].as_u64().unwrap_or(0)).sum();
                out.push(AgentEvent::Context { used: Some(used), window: None });
            }
            // A subagent's message: what it thought, said and did goes to it, not to the reply.
            let parent = v["parent_tool_use_id"].as_str();
            let mut tell = |event: AgentEvent| match parent {
                Some(parent) => out.push(AgentEvent::Sub { parent: parent.to_owned(), event: Box::new(event) }),
                None => out.push(event),
            };
            for block in v["message"]["content"].as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("tool_use") => {
                        let (id, name, input) = (str_of(&block["id"]), str_of(&block["name"]), &block["input"]);
                        // A call to the list of steps (`TodoWrite`, or `TaskCreate` and
                        // `TaskUpdate`) is told by what it does to the list.
                        let listed = crate::todo::op(&id, &name, input);
                        let summary = listed.as_ref().map_or_else(|| tool_summary(input), |op| short(&op.summary(), 160));
                        tell(AgentEvent::ToolUse { id: id.clone(), name: name.clone(), summary });
                        // The agent's own list goes over the composer. A subagent's list is its
                        // own affair, as in the Electron app.
                        if parent.is_none()
                            && let Some(op) = listed
                        {
                            tell(AgentEvent::Todo(op));
                        }
                        // The call that starts a subagent (`Agent`; `Task` in earlier versions).
                        if parent.is_none() && matches!(name.as_str(), "Agent" | "Task") && input["prompt"].is_string() {
                            let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                            let state = SubState {
                                title: text("description").or_else(|| Some("Subagent".to_owned())),
                                kind: text("subagent_type"),
                                prompt: text("prompt"),
                                status: Some(SubStatus::Running),
                                background: input["run_in_background"].as_bool().unwrap_or(false),
                                ..Default::default()
                            };
                            tell(AgentEvent::SubState { id, state });
                        }
                    }
                    // The reply's own text and thinking came as deltas already.
                    Some("text") if parent.is_some() => tell(AgentEvent::Text(str_of(&block["text"]))),
                    Some("thinking") if parent.is_some() => tell(AgentEvent::Thinking(str_of(&block["thinking"]))),
                    _ => {}
                }
            }
        }
        Some("user") => {
            let parent = v["parent_tool_use_id"].as_str();
            for block in v["message"]["content"].as_array().into_iter().flatten() {
                if block["type"] == "tool_result" {
                    let event = AgentEvent::ToolResult {
                        id: str_of(&block["tool_use_id"]),
                        output: content_text(&block["content"]),
                        is_error: block["is_error"].as_bool().unwrap_or(false),
                    };
                    out.push(match parent {
                        Some(parent) => AgentEvent::Sub { parent: parent.to_owned(), event: Box::new(event) },
                        None => event,
                    });
                }
            }
        }
        Some("result") if v["is_error"].as_bool() == Some(true) => out.push(AgentEvent::Error(failure(v))),
        _ => {}
    }
    // The messages of the talk itself, and what its tools gave back: each has a name that a copy
    // of the session can end with. A subagent has a talk of its own.
    if matches!(v["type"].as_str(), Some("assistant" | "user"))
        && v["parent_tool_use_id"].is_null()
        && let (Some(session), Some(last)) = (v["session_id"].as_str(), v["uuid"].as_str())
    {
        out.push(AgentEvent::Mark(Point { session: session.to_owned(), last: last.to_owned() }));
    }
    out
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

pub(super) fn content_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|i| i["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What a tool call is about: the most telling argument. Without any it is empty.
pub(super) fn tool_summary(input: &Value) -> String {
    if input.is_null() || input.as_object().is_some_and(serde_json::Map::is_empty) {
        return String::new();
    }
    for key in ["command", "file_path", "path", "pattern", "url", "description", "query"] {
        if let Some(s) = input[key].as_str() {
            return whole(s, GIVEN);
        }
    }
    // Questions for the user: the first one says what it is about.
    if let Some(s) = input["questions"][0]["question"].as_str() {
        return whole(s, GIVEN);
    }
    whole(&input.to_string(), GIVEN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::PLAN_CAPTURED;

    fn request(access: Access, somebody_answers: bool) -> TurnRequest {
        super::super::test_request(crate::model::ProviderKind::Claude, access, somebody_answers)
    }

    fn has(args: &[OsString], flag: &str, value: &str) -> bool {
        args.windows(2).any(|pair| pair[0] == flag && pair[1] == value)
    }

    #[test]
    fn a_turn_can_bring_its_own_mcp_servers() {
        let mut req = request(Access::Full, true);
        assert!(!args(&req).iter().any(|x| x == "--mcp-config"));
        req.mcp = Some("/p/roblox-mcp.json".into());
        assert!(has(&args(&req), "--mcp-config", "/p/roblox-mcp.json"));
    }

    #[test]
    fn a_question_on_the_side_leaves_no_session() {
        let kept = |once| {
            let a = args(&TurnRequest { once, ..request(Access::Supervised, false) });
            (a.iter().any(|x| x == "--no-session-persistence"), has(&a, "--tools", ""))
        };
        assert_eq!((kept(Once::No), kept(Once::Looks), kept(Once::Words)), ((false, false), (true, false), (true, true)));
    }

    #[test]
    fn a_turn_turns_to_the_user_where_somebody_answers() {
        for access in [Access::Supervised, Access::AutoEdits, Access::Auto, Access::Full] {
            // Its questions reach the user in every mode.
            let a = args(&request(access, true));
            assert!(has(&a, "--permission-prompt-tool", "stdio") && has(&a, "--input-format", "stream-json"), "{access:?}");
            assert!(request(access, true).two_way());
            // Leave to act is asked for in every mode but full access.
            assert_eq!(request(access, true).can_ask(), access != Access::Full, "{access:?}");
            // Nobody to ask (a pull request's description is written that way): as before.
            let a = args(&request(access, false));
            assert!(!a.iter().any(|x| x == "--permission-prompt-tool" || x == "--input-format"), "{access:?}");
            assert!(!request(access, false).two_way() && !request(access, false).can_ask());
        }
        // Pi is the one agent that is not spoken to this way yet.
        let mut other = request(Access::Supervised, true);
        other.provider = crate::model::ProviderKind::Pi;
        assert!(!other.two_way() && other.read_only());
        other.provider = crate::model::ProviderKind::Codex;
        assert!(other.two_way() && other.can_ask() && !other.read_only());
        // The project is read-only in the sandbox only where Supervised cannot ask.
        assert!(request(Access::Supervised, false).read_only());
        assert!(!request(Access::Supervised, true).read_only());
        assert!(!request(Access::Full, false).read_only());
    }

    #[test]
    fn a_turn_that_plans_first_runs_in_plan_mode() {
        for access in [Access::Supervised, Access::AutoEdits, Access::Auto, Access::Full] {
            let mut req = request(access, true);
            assert!(has(&args(&req), "--permission-mode", access.claude_mode()), "{access:?}");
            req.plan = true;
            let a = args(&req);
            assert!(has(&a, "--permission-mode", "plan"), "{access:?}");
            assert_eq!(a.iter().filter(|x| *x == "--permission-mode").count(), 1);
            // The plan comes in over the way the agent asks for leave, and who is asked for
            // leave is the access mode's matter as before.
            assert!(has(&a, "--permission-prompt-tool", "stdio"), "{access:?}");
            assert_eq!(req.can_ask(), access != Access::Full, "{access:?}");
        }
    }

    #[test]
    fn what_was_allowed_for_the_session_is_allowed_in_later_turns() {
        let mut req = request(Access::Supervised, true);
        req.allowed = vec!["Bash(npm test:*)".into(), "Edit".into()];
        assert!(has(&args(&req), "--allowedTools", "Bash(npm test:*),Edit"));
        req.access = Access::Auto;
        assert!(has(&args(&req), "--allowedTools", "Bash(npm test:*),Edit"));
        // Where nothing is asked there is nothing to allow.
        req.access = Access::Full;
        assert!(!args(&req).iter().any(|x| x == "--allowedTools"));
        // What Codex was allowed in the same thread is not Claude's to read.
        req.access = Access::Supervised;
        req.allowed = vec!["codex-command:git push, then more".into(), "Edit".into(), "codex-file:src/a.rs".into(), "acp-edits".into()];
        assert!(has(&args(&req), "--allowedTools", "Edit"));
        req.allowed.remove(1);
        assert!(!args(&req).iter().any(|x| x == "--allowedTools"));
    }

    const ASK: &str = r#"{"type":"control_request","request_id":"req_1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"npm test","description":"Run the tests"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"npm test:*"}],"behavior":"allow","destination":"localSettings"}],"tool_use_id":"toolu_1"}}"#;

    #[test]
    fn a_permission_request_is_put_to_the_user() {
        let v: Value = serde_json::from_str(ASK).unwrap();
        assert_eq!(control(&v), Some(Control::Ask { id: "req_1".into() }));
        let ask = ask_of("req_1", &v["request"]);
        assert_eq!(ask, Ask { id: "req_1".into(), kind: AskKind::Command, tool: "Bash".into(), detail: "npm test".into(), ..Default::default() });
        // What the CLI says of the request comes first; the thing itself follows unless named.
        let titled = serde_json::json!({"tool_name": "Write", "input": {"file_path": "src/a.rs", "content": "x"}, "title": "Claude wants to write a file"});
        let ask = ask_of("r", &titled);
        assert_eq!((ask.kind, ask.detail.as_str()), (AskKind::FileChange, "Claude wants to write a file\nsrc/a.rs"));
        let named = serde_json::json!({"tool_name": "Read", "input": {"file_path": "/etc/hosts"}, "title": "Claude wants to read /etc/hosts"});
        let ask = ask_of("r", &named);
        assert_eq!((ask.kind, ask.detail.as_str()), (AskKind::FileRead, "Claude wants to read /etc/hosts"));
        // A tool without a command or a file shows its arguments.
        let other = serde_json::json!({"tool_name": "mcp__db__query", "input": {"sql": "select 1"}});
        let ask = ask_of("r", &other);
        assert_eq!((ask.kind, ask.detail.as_str()), (AskKind::Command, r#"mcp__db__query: {"sql":"select 1"}"#));
        let files = serde_json::json!({"tool_name": "mcp__files__drop", "input": {"path": "/srv", "deep": true}});
        assert_eq!(ask_of("r", &files).detail, r#"mcp__files__drop: {"deep":true,"path":"/srv"}"#);
        // Nothing of it is left out without a word.
        let script = format!("cat > run.sh <<'E'\n{}\nE\nsh run.sh", "echo tide\n".repeat(200));
        assert_eq!(ask_of("r", &serde_json::json!({"tool_name": "Bash", "input": {"command": script}})).detail, script);
        let long = serde_json::json!({"tool_name": "mcp__db__query", "input": {"sql": "x".repeat(30_000)}});
        assert!(ask_of("r", &long).detail.ends_with("[… and 10026 more characters that are not shown]"));
        // The turn's own lines are no control lines.
        assert_eq!(control(&serde_json::json!({"type": "assistant"})), None);
        assert_eq!(control(&serde_json::json!({"type": "control_cancel_request", "request_id": "req_1"})), Some(Control::Cancel { id: "req_1".into() }));
        assert_eq!(control(&serde_json::json!({"type": "control_request", "request_id": "req_2", "request": {"subtype": "hook_callback"}})), Some(Control::Other { id: "req_2".into(), subtype: "hook_callback".into() }));
    }

    #[test]
    fn answers_are_worded_as_the_cli_expects() {
        let v: Value = serde_json::from_str(ASK).unwrap();
        let answer = |decision| -> Value {
            let line = permission_response("req_1", &v["request"], decision);
            assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "one line");
            let out: Value = serde_json::from_str(&line).unwrap();
            assert_eq!((out["type"].as_str(), out["response"]["subtype"].as_str(), out["response"]["request_id"].as_str()), (Some("control_response"), Some("success"), Some("req_1")));
            out["response"]["response"].clone()
        };
        let approve = answer(Decision::Approve);
        assert_eq!(approve, serde_json::json!({"behavior": "allow", "updatedInput": {"command": "npm test", "description": "Run the tests"}, "toolUseID": "toolu_1", "decisionClassification": "user_temporary"}));
        // For the session: what the CLI suggested, kept for the session only.
        let always = answer(Decision::ApproveForSession);
        assert_eq!(always["decisionClassification"], "user_permanent");
        assert_eq!(always["updatedPermissions"], serde_json::json!([{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test:*"}], "behavior": "allow", "destination": "session"}]));
        assert_eq!(allowed_rules(&v["request"]), ["Bash(npm test:*)"]);
        let decline = answer(Decision::Decline);
        assert_eq!(decline, serde_json::json!({"behavior": "deny", "message": "User declined tool execution.", "toolUseID": "toolu_1", "decisionClassification": "user_reject"}));
        let cancel = answer(Decision::Cancel);
        assert_eq!((cancel["behavior"].as_str(), cancel["interrupt"].as_bool(), cancel["message"].as_str()), (Some("deny"), Some(true), Some("User cancelled tool execution.")));
        // Without a suggestion the whole tool is allowed.
        let bare = serde_json::json!({"tool_name": "WebFetch", "input": {"url": "https://example.com"}, "tool_use_id": "t"});
        let line = permission_response("r", &bare, Decision::ApproveForSession);
        let out: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(out["response"]["response"]["updatedPermissions"], serde_json::json!([{"type": "addRules", "rules": [{"toolName": "WebFetch"}], "behavior": "allow", "destination": "session"}]));
        assert_eq!(allowed_rules(&bare), ["WebFetch"]);
        // A refusal of our own carries its reason to the agent.
        let out: Value = serde_json::from_str(&refusal("req_3", &bare, NO_QUESTIONS)).unwrap();
        assert_eq!(out["response"]["response"], serde_json::json!({"behavior": "deny", "message": NO_QUESTIONS, "toolUseID": "t"}));
        // A request we cannot serve is told so.
        let out: Value = serde_json::from_str(&error_response("req_9", "no")).unwrap();
        assert_eq!(out, serde_json::json!({"type": "control_response", "response": {"subtype": "error", "request_id": "req_9", "error": "no"}}));
    }

    const QUESTIONS: &str = r#"{"type":"control_request","request_id":"req_7","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":" Which library should format dates? ","header":"Library","options":[{"label":"date-fns","description":"Small, tree-shakeable."},{"label":" dayjs "},{"description":"no label"}],"multiSelect":false},{"question":"Which outputs do you want?","options":[{"label":"CSV","description":""},{"label":"JSON","description":"For scripts."}],"multiSelect":true},{"question":"  ","header":"Empty","options":[]}],"metadata":{"source":"x"}},"tool_use_id":"toolu_7"}}"#;

    #[test]
    fn an_agents_questions_are_put_to_the_user() {
        let v: Value = serde_json::from_str(QUESTIONS).unwrap();
        assert_eq!(control(&v), Some(Control::Ask { id: "req_7".into() }));
        let ask = ask_of("req_7", &v["request"]);
        assert_eq!((ask.kind, ask.tool.as_str(), ask.detail.as_str()), (AskKind::Questions, "AskUserQuestion", "Which library should format dates?"));
        let choice = |label: &str, description: &str| Choice { label: label.into(), description: description.into() };
        assert_eq!(
            ask.questions,
            vec![
                // Words are trimmed; an option without a label is left out.
                Question { header: "Library".into(), question: "Which library should format dates?".into(), options: vec![choice("date-fns", "Small, tree-shakeable."), choice("dayjs", "")], multi: false, choices_only: false },
                // A question without a header is numbered; one without words is left out.
                Question { header: "Question 2".into(), question: "Which outputs do you want?".into(), options: vec![choice("CSV", ""), choice("JSON", "For scripts.")], multi: true, choices_only: false },
            ]
        );
        // Input that is no list of questions holds none: such a call is refused, not shown.
        assert!(questions_of(&serde_json::json!({"questions": "?"})).is_empty());
        assert!(ask_of("r", &serde_json::json!({"tool_name": "AskUserQuestion", "input": {}})).questions.is_empty());
        // The step in the timeline is named by the first question.
        let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_7","name":"AskUserQuestion","input":{"questions":[{"question":"Which library should format dates?","header":"Library","options":[]}]}}]}}"#;
        assert_eq!(parse_line(call), vec![AgentEvent::ToolUse { id: "toolu_7".into(), name: "AskUserQuestion".into(), summary: "Which library should format dates?".into() }]);
    }

    #[test]
    fn answers_to_questions_go_back_under_each_questions_text() {
        let v: Value = serde_json::from_str(QUESTIONS).unwrap();
        let answers = vec![("Which library should format dates?".to_owned(), "dayjs".to_owned()), ("Which outputs do you want?".to_owned(), "CSV, JSON".to_owned())];
        let line = answers_response("req_7", &v["request"], &answers);
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "one line");
        let out: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((out["type"].as_str(), out["response"]["subtype"].as_str(), out["response"]["request_id"].as_str()), (Some("control_response"), Some("success"), Some("req_7")));
        let result = &out["response"]["response"];
        assert_eq!((result["behavior"].as_str(), result["toolUseID"].as_str()), (Some("allow"), Some("toolu_7")));
        // The questions go back as they came, with the answers beside them.
        assert_eq!(result["updatedInput"]["questions"], v["request"]["input"]["questions"]);
        assert_eq!(result["updatedInput"]["answers"], serde_json::json!({"Which library should format dates?": "dayjs", "Which outputs do you want?": "CSV, JSON"}));
        assert_eq!(result["updatedInput"].as_object().map(|o| o.len()), Some(2));
    }

    #[test]
    fn a_plan_is_read_from_the_call_that_hands_it_in() {
        assert_eq!(plan_of(&serde_json::json!({"plan": "  # Sync\n\n1. Queue\n  "})).as_deref(), Some("# Sync\n\n1. Queue"));
        assert_eq!(plan_of(&serde_json::json!({"plan": "   "})), None);
        assert_eq!(plan_of(&serde_json::json!({"allowedPrompts": []})), None);
        // The agent is told to stop with the words the Electron app uses.
        let request = serde_json::json!({"subtype": "can_use_tool", "tool_name": "ExitPlanMode", "input": {"plan": "# P"}, "tool_use_id": "toolu_9"});
        let said: Value = serde_json::from_str(&refusal("req_9", &request, PLAN_CAPTURED)).unwrap();
        assert_eq!(said["response"]["response"], serde_json::json!({"behavior": "deny", "message": PLAN_CAPTURED, "toolUseID": "toolu_9"}));
        assert!(PLAN_CAPTURED.starts_with("The client captured your proposed plan."));
    }

    #[test]
    fn a_mode_that_does_not_ask_lets_the_tool_go_on() {
        let v: Value = serde_json::from_str(ASK).unwrap();
        let out: Value = serde_json::from_str(&allow_response("req_1", &v["request"])).unwrap();
        assert_eq!(out["response"]["response"], serde_json::json!({"behavior": "allow", "updatedInput": {"command": "npm test", "description": "Run the tests"}, "toolUseID": "toolu_1"}));
        assert!(asks(Access::Supervised) && asks(Access::AutoEdits) && asks(Access::Auto) && !asks(Access::Full));
    }

    /// Frames as Claude Code 2.1 writes them for a subagent (shortened from a recorded run).
    #[test]
    fn a_subagents_frames_go_to_the_subagent() {
        let sub = |event: AgentEvent| AgentEvent::Sub { parent: "toolu_A".into(), event: Box::new(event) };
        // The call that starts it is a step of the main agent, and the start of a subagent.
        let call = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"description":"Audit src/math.ts","prompt":"Read it and report.","subagent_type":"general-purpose","run_in_background":true}}]}}"#;
        assert_eq!(
            parse_line(call),
            vec![
                AgentEvent::ToolUse { id: "toolu_A".into(), name: "Agent".into(), summary: "Audit src/math.ts".into() },
                AgentEvent::SubState {
                    id: "toolu_A".into(),
                    state: SubState { title: Some("Audit src/math.ts".into()), kind: Some("general-purpose".into()), prompt: Some("Read it and report.".into()), status: Some(SubStatus::Running), background: true, ..Default::default() },
                },
            ]
        );
        let started = r#"{"type":"system","subtype":"task_started","task_id":"a44c","tool_use_id":"toolu_A","description":"Audit src/math.ts","subagent_type":"general-purpose","is_backgrounded":true,"task_type":"local_agent","prompt":"Read it and report."}"#;
        assert!(matches!(&parse_line(started)[..], [AgentEvent::SubState { id, state }] if id == "toolu_A" && state.task.as_deref() == Some("a44c") && state.background && state.status == Some(SubStatus::Running)));
        // Its own messages carry the call's id, and are whole: thinking, steps, results, words.
        let step = r#"{"type":"assistant","parent_tool_use_id":"toolu_A","message":{"content":[{"type":"thinking","thinking":"Look first."},{"type":"tool_use","id":"toolu_c1","name":"Bash","input":{"command":"ls src"}}],"usage":{"input_tokens":9}}}"#;
        assert_eq!(parse_line(step), vec![sub(AgentEvent::Thinking("Look first.".into())), sub(AgentEvent::ToolUse { id: "toolu_c1".into(), name: "Bash".into(), summary: "ls src".into() })]);
        let result = r#"{"type":"user","parent_tool_use_id":"toolu_A","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_c1","content":"math.ts"}]}}"#;
        assert_eq!(parse_line(result), vec![sub(AgentEvent::ToolResult { id: "toolu_c1".into(), output: "math.ts".into(), is_error: false })]);
        let said = r#"{"type":"assistant","parent_tool_use_id":"toolu_A","message":{"content":[{"type":"text","text":"One bug, fixed."}]}}"#;
        assert_eq!(parse_line(said), vec![sub(AgentEvent::Text("One bug, fixed.".into()))]);
        // Its words as they come are not the reply's.
        let delta = r#"{"type":"stream_event","parent_tool_use_id":"toolu_A","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"One"}}}"#;
        assert_eq!(parse_line(delta), vec![]);
        let progress = r#"{"type":"system","subtype":"task_progress","task_id":"a44c","tool_use_id":"toolu_A","description":"Reading src/math.ts","usage":{"total_tokens":58177,"tool_uses":3}}"#;
        assert_eq!(parse_line(progress), vec![AgentEvent::SubState { id: "toolu_A".into(), state: SubState { task: Some("a44c".into()), doing: Some("Reading src/math.ts".into()), tokens: Some(58177), ..Default::default() } }]);
        let done = r#"{"type":"system","subtype":"task_notification","task_id":"a44c","tool_use_id":"toolu_A","status":"completed"}"#;
        assert_eq!(parse_line(done), vec![AgentEvent::SubState { id: "toolu_A".into(), state: SubState { task: Some("a44c".into()), status: Some(SubStatus::Completed), ..Default::default() } }]);
        // The main agent's own text in a whole message is still left to the deltas.
        let own = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"Both agents run."}]}}"#;
        assert_eq!(parse_line(own), vec![]);
        // A tool named Task that starts nothing (a to-do tool, say) is a plain step.
        let todo = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"t9","name":"Task","input":{"subject":"Write tests"}}]}}"#;
        assert_eq!(parse_line(todo).len(), 1);
    }

    /// The agent's own list of steps: written whole, or made task by task.
    #[test]
    fn the_agents_list_of_steps_is_read_from_its_tool_calls() {
        use crate::todo::{Change, Op, Status, Todo};
        let write = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_T","name":"TodoWrite","input":{"todos":[{"content":"Read the code","status":"completed","activeForm":"Reading the code"},{"content":"Fix the drain","status":"in_progress","activeForm":"Fixing the drain"}]}}]}}"#;
        assert_eq!(
            parse_line(write),
            vec![
                AgentEvent::ToolUse { id: "toolu_T".into(), name: "TodoWrite".into(), summary: "Fix the drain".into() },
                AgentEvent::Todo(Op::Write(vec![Todo { text: "Read the code".into(), status: Status::Completed }, Todo { text: "Fix the drain".into(), status: Status::Running }])),
            ]
        );
        // A subagent's list is its own: the call is one of its steps, and that is all.
        let inner = write.replace(r#""parent_tool_use_id":null"#, r#""parent_tool_use_id":"toolu_A""#);
        assert!(matches!(&parse_line(&inner)[..], [AgentEvent::Sub { parent, event }] if parent == "toolu_A" && matches!(&**event, AgentEvent::ToolUse { summary, .. } if summary == "Fix the drain")));
        // The task tools, which the CLI has beside it.
        let create = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_C","name":"TaskCreate","input":{"subject":"Write the test","description":"A test for the drain.","activeForm":"Writing the test"}}]}}"#;
        assert_eq!(
            parse_line(create),
            vec![AgentEvent::ToolUse { id: "toolu_C".into(), name: "TaskCreate".into(), summary: "Write the test".into() }, AgentEvent::Todo(Op::Create { call: "toolu_C".into(), text: "Write the test".into() })]
        );
        let update = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_U","name":"TaskUpdate","input":{"taskId":"1","status":"in_progress"}}]}}"#;
        assert_eq!(
            parse_line(update),
            vec![
                AgentEvent::ToolUse { id: "toolu_U".into(), name: "TaskUpdate".into(), summary: "#1 started".into() },
                AgentEvent::Todo(Op::Update { task: "1".into(), change: Change { status: Some(Status::Running), ..Default::default() } }),
            ]
        );
        // Any other tool keeps its most telling argument.
        let other = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"toolu_B","name":"Bash","input":{"command":"ls"}}]}}"#;
        assert_eq!(parse_line(other), vec![AgentEvent::ToolUse { id: "toolu_B".into(), name: "Bash".into(), summary: "ls".into() }]);
    }

    #[test]
    fn a_command_is_the_last_text_of_its_message() {
        let content = |line: Value| line["message"]["content"].clone();
        let text = |words: &str| serde_json::json!({"type": "text", "text": words});
        assert_eq!(content(user_message("fix it", None, &[]).unwrap()), serde_json::json!([text("fix it")]));
        assert_eq!(content(user_message("", Some("/review the last commit"), &[]).unwrap()), serde_json::json!([text("/review the last commit")]));
        assert_eq!(content(user_message("before", Some("/review"), &[]).unwrap()), serde_json::json!([text("before"), text("/review")]));
        // An image stands between the two.
        let file = std::env::temp_dir().join(format!("polaris-command-{}.png", std::process::id()));
        std::fs::write(&file, b"png").unwrap();
        let image = crate::attachment::Attachment { name: "a.png".into(), mime: "image/png".into(), path: file.clone(), bytes: 3 };
        let parts = content(user_message("before", Some("/review"), &[image]).unwrap());
        let _ = std::fs::remove_file(file);
        assert_eq!((&parts[0], &parts[1]["type"], &parts[2]), (&text("before"), &serde_json::json!("image"), &text("/review")));
        // It takes a message with parts, whoever is there to answer.
        let mut req = request(Access::Supervised, false);
        assert!(!has(&args(&req), "--input-format", "stream-json"));
        req.command = Some("/review".into());
        assert!(has(&args(&req), "--input-format", "stream-json"));
    }

    #[test]
    fn it_is_asked_for_its_commands_without_a_talk() {
        let (there, anywhere) = (ask_args(true), ask_args(false));
        assert!(there.contains(&"--no-session-persistence") && there.contains(&"--strict-mcp-config") && there.contains(&r#"{"disableAllHooks":true}"#));
        assert!(there.contains(&"--setting-sources=user,project,local") && anywhere.contains(&"--setting-sources=user"));
        let init = r#"{"type":"system","subtype":"init","session_id":"abc","slash_commands":["compact","review"]}"#;
        let named = |name: &str| crate::commands::Command { name: name.into(), ..Default::default() };
        assert_eq!(parse_line(init), [AgentEvent::Session("abc".into()), AgentEvent::Commands(vec![named("compact"), named("review")])]);
    }

    #[test]
    fn words_that_were_not_streamed_are_told_whole() {
        let mut words = Words::default();
        let mut told = |line: &str| words.untold(&serde_json::from_str(line).unwrap());
        let delta = r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
        let whole = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"Hi"}]}}"#;
        let result = r#"{"type":"result","is_error":false,"result":"Hi"}"#;
        // As the model writes them: the message and the result only say them again.
        assert_eq!((told(delta), told(whole), told(result)), (None, None, None));
        // The next message could not be streamed.
        assert_eq!((told(whole), told(result)), (Some("Hi".into()), None));
        // What Claude Code answered itself, in either way.
        let own = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"model":"<synthetic>","content":[{"type":"text","text":"Context: 12%"}]}}"#;
        assert_eq!((told(own), told(r#"{"type":"result","is_error":false,"num_turns":0,"result":"Context: 12%"}"#)), (Some("Context: 12%".into()), None));
        assert_eq!(told(r#"{"type":"result","is_error":false,"num_turns":0,"result":"<local-command-stdout>Context: 12%</local-command-stdout>"}"#), Some("Context: 12%".into()));
        assert_eq!(told(r#"{"type":"result","is_error":false,"num_turns":0,"result":""}"#), None);
        // Thoughts and calls are no words, a subagent's are its own, and an error is told as one.
        assert_eq!(told(r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hm"},{"type":"tool_use","id":"t","name":"Bash","input":{}}]}}"#), None);
        assert_eq!(told(r#"{"type":"assistant","parent_tool_use_id":"t","message":{"content":[{"type":"text","text":"from below"}]}}"#), None);
        assert_eq!(told(r#"{"type":"assistant","error":"authentication_failed","message":{"model":"<synthetic>","content":[{"type":"text","text":"Failed"}]}}"#), None);
        assert_eq!(told(r#"{"type":"result","is_error":true,"result":"Failed"}"#), None);
    }

    #[test]
    fn reads_model_and_cost() {
        let init = r#"{"type":"system","subtype":"init","session_id":"abc","model":"claude-opus-5-5"}"#;
        assert_eq!(parse_line(init), vec![AgentEvent::Session("abc".into()), AgentEvent::Model("claude-opus-5-5".into())]);
        let res = r#"{"type":"result","is_error":false,"total_cost_usd":0.5,"modelUsage":{"claude-opus-5-5":{"inputTokens":10,"outputTokens":20,"costUSD":0.5}}}"#;
        assert_eq!(
            parse_line(res),
            vec![AgentEvent::Cost { model: "claude-opus-5-5".into(), cost_usd: 0.5, input_tokens: 10, output_tokens: 20 }]
        );
    }

    #[test]
    fn reads_context_use() {
        let msg = r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[],"usage":{"input_tokens":5,"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":20}}}"#;
        assert_eq!(parse_line(msg), vec![AgentEvent::Context { used: Some(1125), window: None }]);
        let sub = r#"{"type":"assistant","parent_tool_use_id":"t1","message":{"content":[],"usage":{"input_tokens":5}}}"#;
        assert_eq!(parse_line(sub), vec![]);
        let res = r#"{"type":"result","is_error":false,"modelUsage":{"m":{"inputTokens":1,"outputTokens":2,"costUSD":0.1,"contextWindow":200000}}}"#;
        assert_eq!(parse_line(res)[0], AgentEvent::Context { used: None, window: Some(200000) });
    }

    #[test]
    fn a_compaction_is_told_as_it_goes() {
        let status = |rest: &str| parse_line(&format!(r#"{{"type":"system","subtype":"status",{rest},"session_id":"s","uuid":"u"}}"#));
        assert_eq!(status(r#""status":"compacting""#), [AgentEvent::Compaction(Compaction::Running)]);
        // Its boundary says that it went well, and how full the context is now.
        let boundary = r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":155000,"post_tokens":22400},"session_id":"s","uuid":"u"}"#;
        assert_eq!(parse_line(boundary), [AgentEvent::Context { used: Some(22400), window: None }, AgentEvent::Compaction(Compaction::Done { before: Some(155000), after: Some(22400) })]);
        assert!(status(r#""status":null,"compact_result":"success""#).is_empty());
        assert_eq!(status(r#""status":null,"compact_result":"failed","compact_error":"Not enough messages to compact.""#), [AgentEvent::Compaction(Compaction::Failed)]);
        // What else a status says is not about that.
        assert!(status(r#""status":"requesting""#).is_empty());
        // An older version does not count what is left.
        let old = r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual","pre_tokens":9000}}"#;
        assert_eq!(parse_line(old), [AgentEvent::Compaction(Compaction::Done { before: Some(9000), after: None })]);
    }

    #[test]
    fn a_turn_goes_on_from_an_earlier_message_in_a_copy_of_the_session() {
        let mut req = request(Access::Full, false);
        (req.session_id, req.anew) = (Some("s1".into()), Some("The talk so far. hi".into()));
        let resumed = |req: &TurnRequest| args(req).iter().skip_while(|a| *a != "--resume").map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(resumed(&req), ["--resume", "s1"]);
        req.from = Some(Point { session: "s0".into(), last: "u7".into() });
        assert_eq!(resumed(&req), ["--resume", "s0", "--resume-session-at=u7", "--fork-session"]);
        // Every message of the talk can be the last of a copy: what the agent says and does, and
        // what came of it. A subagent's are in a talk of their own, and news are none.
        let line = |kind: &str, parent: &str| format!(r#"{{"type":"{kind}","message":{{"content":[]}},"parent_tool_use_id":{parent},"session_id":"s1","uuid":"u8"}}"#);
        let mark = [AgentEvent::Mark(Point { session: "s1".into(), last: "u8".into() })];
        assert_eq!((parse_line(&line("assistant", "null")), parse_line(&line("user", "null"))), (mark.to_vec(), mark.to_vec()));
        assert_eq!((parse_line(&line("assistant", r#""t1""#)), parse_line(&line("rate_limit_event", "null"))), (vec![], vec![]));
    }

    #[test]
    fn a_turn_that_could_not_begin_is_tried_another_way() {
        // Hooks may speak before a session that is not there is found missing.
        let refused = |lines: &[&str]| {
            let mut start = Start::default();
            let on: Vec<bool> = lines.iter().map(|line| start.goes_on(&serde_json::from_str(line).unwrap())).collect();
            (on, start.refused)
        };
        let gone = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["[ede_diagnostic] x","No conversation found with session ID: s1"]}"#;
        let init = r#"{"type":"system","subtype":"init","session_id":"s1"}"#;
        let why = "No conversation found with session ID: s1";
        assert_eq!(refused(&[r#"{"type":"system","subtype":"hook_started"}"#, gone]), (vec![true, false], Some(why.to_owned())));
        assert_eq!(refused(&[init, gone]), (vec![true, true], None), "that is how the turn ended");
        assert_eq!(parse_line(gone), [AgentEvent::Error(why.into())]);

        let failed = |why: &str, silent: bool| Unheard { why: why.into(), silent };
        let req = TurnRequest { session_id: Some("s1".into()), anew: Some("The talk so far. hi".into()), ..request(Access::Full, true) };
        let then = |req: &TurnRequest, failed: Unheard| instead(req, &failed).map(|next| (next.prompt, next.session_id, next.answers.is_some()));
        let anew = || Some(("The talk so far. hi".to_owned(), None, true));
        assert_eq!(then(&req, failed(why, false)), anew());
        // One that knows nothing of a flag says so, and never began either.
        let plain = Some(("hi".to_owned(), Some("s1".to_owned()), false));
        assert_eq!(then(&req, failed("claude exited with 1: error: unknown option '--permission-prompt-tool'", true)), plain);
        assert_eq!(then(&req, failed("Not logged in", false)), None);
        // An earlier point can be out of reach in many ways.
        let from = Some(Point { session: "s1".into(), last: "u7".into() });
        assert_eq!(then(&TurnRequest { from: from.clone(), ..req.clone() }, failed("No message found with message.uuid of: u7", false)), anew());
        assert_eq!(then(&TurnRequest { from, anew: None, ..req.clone() }, failed(why, false)), None, "there is nothing to tell it");

        // Started the plain way it hears nothing more: who says something is told so, and what
        // was said by then goes along.
        let ((steers, steered), (next, prompts)) = (crate::provider::Prompts::channel(), crate::provider::Prompts::channel());
        steers.send(Prompt { text: "and the tests".into(), ..Default::default() }).unwrap();
        let req = TurnRequest { steers: Some(steered), next: Some(prompts), ..req };
        let plain = instead(&req, &failed("error: unknown option", true)).unwrap();
        assert_eq!((plain.prompt.as_str(), plain.steers.is_none(), plain.next.is_none()), ("hi\n\nand the tests", true, true));
        assert!(steers.is_closed() && next.is_closed());
    }

    /// `sh` in place of Claude Code, for a turn in `session`; what it hears and does is noted in
    /// a file. Where there is no `sh` (Windows without Git's) such a test has nothing to run.
    fn scripted(script: &str, session: &str) -> Option<(TurnRequest, tokio::process::Command, std::path::PathBuf)> {
        if cfg!(windows) && std::env::var_os("POLARIS_TEST_SH").is_none() {
            return None;
        }
        let log = std::env::temp_dir().join(format!("polaris-claude-{}-{session}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", script, "sh"]).arg(&log).kill_on_drop(true);
        cmd.env("INIT", serde_json::json!({"type": "system", "subtype": "init", "session_id": session}).to_string());
        cmd.env("OVER", r#"{"type":"result","subtype":"success","is_error":false,"result":""}"#);
        Some((TurnRequest { session_id: Some(session.into()), ..request(Access::Full, true) }, cmd, log))
    }

    /// A turn that is stopped is not cut off: its program hears of it, ends what it is at, and
    /// is waited for before anything else begins in its session.
    #[tokio::test]
    async fn a_program_is_told_of_a_stop_and_leaves() {
        let script = r#"while read -r line; do
  case "$line" in
    *'"interrupt"'*) echo stop >> "$1"; sleep 0.3; printf '{"type":"control_response","response":{"subtype":"success","request_id":"polaris-stop"}}\n';;
    *) echo prompt >> "$1"; printf '%s\n' "$INIT";;
  esac
done
echo left >> "$1""#;
        let Some((req, cmd, log)) = scripted(script, "stop-told") else { return };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let begun = async {
            while let Some(event) = rx.recv().await {
                if matches!(event, AgentEvent::Session(_)) {
                    return true;
                }
            }
            false
        };
        let stopped = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::select! {
                _ = drive(&req, &tx, Held::new(), cmd) => false,
                begun = begun => begun,
            }
        });
        assert_eq!(stopped.await, Ok(true), "the turn began");
        let next = Held::new();
        assert!(!next.alone_in("stop-told", Duration::from_millis(20)).await, "it is still there");
        assert!(next.alone_in("stop-told", Duration::from_secs(30)).await);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "prompt\nstop\nleft\n");
        let _ = std::fs::remove_file(log);
    }

    /// What a program started can hold its output open for hours: the turn is over all the same.
    #[tokio::test]
    async fn a_turn_ends_with_its_program() {
        let script = r#"read -r line; printf '%s\n' "$INIT" "$OVER"; (sleep 8; echo woke >> "$1") & read -r line; echo left >> "$1""#;
        let Some((req, cmd, log)) = scripted(script, "ends-alone") else { return };
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::time::timeout(Duration::from_secs(30), drive(&req, &tx, Held::new(), cmd)).await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "left\n");
        let _ = std::fs::remove_file(log);
    }

    #[test]
    fn a_turn_costs_what_was_spent_since_the_last() {
        let result = |models: Value, all: f64| serde_json::json!({"type": "result", "is_error": false, "total_cost_usd": all, "modelUsage": models, "usage": {"input_tokens": 7, "output_tokens": 3}});
        let model = |cost: f64, input: u64, output: u64| serde_json::json!({"costUSD": cost, "inputTokens": input, "outputTokens": output});
        let mut costs = Costs::default();
        let mut spent = |v: Value| {
            let each = |event| if let AgentEvent::Cost { model, cost_usd, input_tokens, output_tokens } = event { (model, cost_usd, input_tokens, output_tokens) } else { panic!("{event:?}") };
            costs.since(&v).into_iter().map(each).collect::<Vec<_>>()
        };
        let cost = |model: &str, cost: f64, input: u64, output: u64| (model.to_owned(), cost, input, output);
        assert_eq!(spent(result(serde_json::json!({"a": model(0.5, 10, 2)}), 0.5)), [cost("a", 0.5, 10, 2)]);
        // Its results count on. What nothing was spent on is left out.
        assert_eq!(spent(result(serde_json::json!({"a": model(0.5, 10, 2), "b": model(0.25, 4, 1)}), 0.75)), [cost("b", 0.25, 4, 1)]);
        assert_eq!(spent(result(serde_json::json!({"a": model(1.5, 30, 6), "b": model(0.25, 4, 1)}), 1.75)), [cost("a", 1.0, 20, 4)]);
        // It began to count anew.
        assert_eq!(spent(result(serde_json::json!({"a": model(0.5, 5, 1)}), 0.5)), [cost("a", 0.5, 5, 1)]);
        // One that does not tell the models apart says what the turn took in, and what all cost.
        assert_eq!(spent(result(Value::Null, 0.75)), [cost("claude", 0.25, 7, 3)]);
        assert_eq!(spent(result(Value::Null, 1.0)), [cost("claude", 0.25, 7, 3)]);
        assert_eq!(spent(result(Value::Null, 0.5)), [cost("claude", 0.5, 7, 3)]);
    }

    #[test]
    fn parses_stream() {
        let init = r#"{"type":"system","subtype":"init","session_id":"abc"}"#;
        assert_eq!(parse_line(init), vec![AgentEvent::Session("abc".into())]);
        let stop = r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#;
        assert_eq!(parse_line(stop), vec![AgentEvent::Said]);
        let other = r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"}}}"#;
        assert_eq!(parse_line(other), vec![]);
        let d = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}}"#;
        assert_eq!(parse_line(d), vec![AgentEvent::Text("Hi".into())]);
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls -la"}}]}}"#;
        assert_eq!(
            parse_line(tool),
            vec![AgentEvent::ToolUse { id: "t1".into(), name: "Bash".into(), summary: "ls -la".into() }]
        );
        let res = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#;
        assert_eq!(
            parse_line(res),
            vec![AgentEvent::ToolResult { id: "t1".into(), output: "ok".into(), is_error: false }]
        );
        assert!(parse_line("not json").is_empty());
    }
}
