//! What the tests play an agent with.

use super::{Family, Standing};
use crate::catalog::Access;
use crate::provider::TurnRequest;
use serde_json::{Value, json};
use std::process::Stdio;

pub(super) fn turn_request(provider: crate::model::ProviderKind, access: Access, somebody_answers: bool) -> TurnRequest {
    super::super::test_request(provider, access, somebody_answers)
}

/// A request for leave to do something of this kind.
pub(super) fn request(kind: &str, id: &str) -> Value {
    json!({"toolCall":{"toolCallId":id,"kind":kind},"options":[
        {"optionId":"a1","kind":"allow_once"},{"optionId":"a2","kind":"allow_always"},{"optionId":"r1","kind":"reject_once"}]})
}

/// A request for leave to run `npm test`, with ACP's three usual options.
pub(super) fn command_request() -> Value {
    json!({"sessionId":"s","toolCall":{"toolCallId":"t1","kind":"execute","title":"Run npm test","rawInput":{"command":"npm test"}},"options":[
        {"optionId":"a1","name":"Allow","kind":"allow_once"},{"optionId":"a2","name":"Always allow","kind":"allow_always"},{"optionId":"r1","name":"Reject","kind":"reject_once"}]})
}

/// What OpenCode 2.6.7 sent for two questions of its question tool.
pub(super) fn form_request() -> Value {
    json!({"mode":"form","sessionId":"s","toolCallId":"call_5a","message":"Questions","requestedSchema":{"type":"object","required":[],"properties":{
        "q0":{"type":"string","title":"Button colour","description":"Which colour should the button be?","oneOf":[{"const":"red","title":"Red","description":"Make the button red."},{"const":"blue","title":"Blue","description":"Make the button blue."}]},
        "q0_custom":{"type":"string","title":"Button colour (other)","description":"Type your own answer"},
        "q1":{"type":"array","title":"Sizes","description":"Which sizes should be shipped?","items":{"anyOf":[{"const":"S","title":"Small"},{"const":"M","title":"Medium"},{"const":"L","title":"Large, tall"}]}},
        "q1_custom":{"type":"string","title":"Sizes (other)","description":"Add your own answer"}}}})
}

/// As the adapter for Claude Code asks it: "Ready to code?".
pub(super) fn way_out(kind: Option<&str>) -> Value {
    let options = json!([{"kind":"allow_always","name":"Yes, and auto-accept edits","optionId":"acceptEdits"}, {"kind":"allow_once","name":"Yes, and manually approve edits","optionId":"default"}, {"kind":"reject_once","name":"No, keep planning","optionId":"plan"}]);
    let mut params = json!({"sessionId":"s","options":options,"toolCall":{"toolCallId":"exit-1","title":"Ready to code?","rawInput":{"plan":"# Piers\n\nCount them.\n"}}});
    if let Some(kind) = kind {
        params["toolCall"]["kind"] = json!(kind);
    }
    params
}

/// The tests that play an agent with `sh` stay out on Windows unless they are asked for
/// (`POLARIS_TEST_SH=1`, with Git's `sh` and its tools on `PATH`).
pub(super) fn no_sh() -> bool {
    cfg!(windows) && std::env::var_os("POLARIS_TEST_SH").is_none()
}

/// `sh` running `script`, which finds `lines` as `$L1`, `$L2`, …: a line of JSON handed
/// over as an argument does not arrive whole under Git's `sh`.
/// What reads on to the end of its input does so without `cat`: Git's `sh` cannot always start
/// another program on a busy computer, and then neither goes on nor ends.
pub(super) fn scripted(script: &str, lines: impl IntoIterator<Item = Value>) -> tokio::process::Command {
    let mut agent = tokio::process::Command::new("sh");
    agent.args(["-c", script, "sh"]).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
    for (at, line) in lines.into_iter().enumerate() {
        agent.env(format!("L{}", at + 1), line.to_string());
    }
    agent
}

pub(super) fn child(session: &str, status: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "opencode/session/child_update", "params": {"rootSessionId": "s", "childSessionId": session, "parentSessionId": "s", "depth": 1, "type": "status", "status": status}})
}

pub(super) fn says(session: &str, kind: &str, message: &str, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": kind, "messageId": message, "content": {"type": "text", "text": text}}}})
}

/// Stand-in records: a session has work for as long as a file of its name lies here.
pub(super) fn marks() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("polaris-acp-family-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(super) fn marked(sessions: &[String], _since: u64) -> Option<Standing> {
    Some(Standing { busy: sessions.iter().filter(|session| marks().join(session.as_str()).exists()).cloned().collect(), work: vec![] })
}

/// An agent that keeps records, which only say who has work.
pub(super) fn family(look: fn(&[String], u64) -> Option<Standing>) -> Family {
    Family { look, reports: |_, _| vec![], failed: |_, _| None }
}
