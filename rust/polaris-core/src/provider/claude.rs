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
mod tests;
