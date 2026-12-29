//! The items of a Codex turn that are steps of the agent, and how a step is told to the app.

use crate::provider::claude::{content_text, tool_summary};
use crate::provider::{AgentEvent, GIVEN, short, whole};
use serde_json::Value;

/// The item that stands for summing the talk up.
pub(super) const COMPACTION: &str = "contextCompaction";

/// How long the title of something found may get.
const WIDE: usize = 160;

/// A step: its id, the tool's name and what it is about. `None`: the item is none, as it is
/// chat text, told in another way, or of a kind that nobody knows here yet.
pub(super) fn tool_item(item: &Value) -> Option<(String, String, String)> {
    let word = |v: &Value| v.as_str().map(str::trim).unwrap_or_default().to_owned();
    let (name, summary) = match item["type"].as_str()? {
        "commandExecution" => ("Bash".to_owned(), whole(&script(item["command"].as_str().unwrap_or_default()), GIVEN)),
        "fileChange" => {
            let paths: Vec<&str> = item["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect();
            ("Edit".to_owned(), whole(&paths.join(", "), GIVEN))
        }
        // As Claude names the tools of an MCP server.
        "mcpToolCall" => (format!("mcp__{}__{}", word(&item["server"]), word(&item["tool"])), tool_summary(&item["arguments"])),
        "dynamicToolCall" => {
            let names = [word(&item["namespace"]), word(&item["tool"])];
            (names.iter().filter(|n| !n.is_empty()).map(String::as_str).collect::<Vec<_>>().join("."), tool_summary(&item["arguments"]))
        }
        "webSearch" => ("WebSearch".to_owned(), whole(&looked_up(item), GIVEN)),
        "imageView" => ("Read".to_owned(), word(&item["path"])),
        "imageGeneration" => ("image_generation".to_owned(), whole(&word(&item["revisedPrompt"]), GIVEN)),
        _ => return None,
    };
    Some((item["id"].as_str()?.to_owned(), name, summary))
}

/// How a step ended. What it is about is told once more where that was not known when it began.
pub(super) fn tool_result(item: &Value) -> Vec<AgentEvent> {
    let Some((id, _, summary)) = tool_item(item) else { return vec![] };
    let mut out = vec![];
    if matches!(item["type"].as_str(), Some("webSearch" | "imageGeneration")) && !summary.is_empty() {
        out.push(AgentEvent::ToolAbout { id: id.clone(), summary });
    }
    let status = item["status"].as_str();
    let is_error = matches!(status, Some("failed" | "declined")) || item["exitCode"].as_i64().is_some_and(|code| code != 0) || item["success"] == false;
    let mut output = output(item);
    if output.is_empty() && status == Some("declined") {
        output = "It was not allowed.".into();
    }
    out.push(AgentEvent::ToolResult { id, output, is_error });
    out
}

/// What a web search is for: words, a page, or words on a page. Codex knows it only at the end.
fn looked_up(item: &Value) -> String {
    let word = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let action = &item["action"];
    let queries: Vec<String> = action["queries"].as_array().into_iter().flatten().filter_map(word).collect();
    let page = word(&action["url"]);
    match (word(&action["pattern"]), page) {
        (Some(pattern), Some(page)) => format!("{pattern} on {page}"),
        (None, Some(page)) => page,
        _ if !queries.is_empty() => queries.join(", "),
        _ => word(&action["query"]).or_else(|| word(&item["query"])).unwrap_or_default(),
    }
}

fn output(item: &Value) -> String {
    let word = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    match item["type"].as_str() {
        Some("commandExecution") => word(&item["aggregatedOutput"]),
        Some("mcpToolCall") => {
            let result = &item["result"];
            let said = [word(&item["error"]["message"]), content_text(&result["content"])];
            let said: Vec<&str> = said.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
            // Some servers say it only for programs.
            if said.is_empty() && result["structuredContent"].is_object() { result["structuredContent"].to_string() } else { said.join("\n") }
        }
        Some("dynamicToolCall") => content_text(&item["contentItems"]),
        Some("webSearch") => {
            let found = item["results"].as_array().into_iter().flatten().filter_map(|r| {
                let url = r["url"].as_str()?;
                let title = short(r["title"].as_str().unwrap_or_default(), WIDE);
                Some(if title.is_empty() { url.to_owned() } else { format!("{title}\n{url}") })
            });
            found.collect::<Vec<_>>().join("\n\n")
        }
        Some("imageGeneration") => match item["savedPath"].as_str() {
            Some(path) => path.to_owned(),
            None => word(&item["failure"]["message"]),
        },
        _ => String::new(),
    }
}

/// What a command line runs, without the shell that Codex hands everything to: `git diff` for
/// `/bin/zsh -lc 'git diff'` (`commandDisplayText` in the Electron app). A request for leave
/// keeps the line as it is.
pub(super) fn script(command: &str) -> String {
    let line = command.trim();
    handed_over(line).unwrap_or_else(|| line.to_owned())
}

/// The script of a line that is nothing but a shell with a script. `None`: it is another
/// command, or there is more to it.
fn handed_over(line: &str) -> Option<String> {
    let mut words = words(line)?.into_iter();
    let program = words.next()?;
    let program = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let shell = program.strip_suffix(".exe").unwrap_or(&program);
    let unix = matches!(shell, "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" | "fish");
    if !unix && !matches!(shell, "powershell" | "pwsh") {
        return None;
    }
    loop {
        let option = words.next()?;
        let letters = option.strip_prefix('-')?;
        match (unix, letters.to_ascii_lowercase().as_str()) {
            (true, "-command") | (false, "command" | "c") => break,
            (true, "o" | "-rcfile" | "-init-file") | (false, "executionpolicy") => drop(words.next()?),
            (true, _) if letters.chars().all(|c| c.is_ascii_alphabetic()) && letters.contains('c') => break,
            (true, "" | "-") => return None,
            (false, "nologo" | "noprofile" | "noninteractive") | (true, _) => {}
            _ => return None,
        }
    }
    let script = words.next()?.trim().to_owned();
    // What comes after it are the script's own arguments.
    (words.next().is_none() && !script.is_empty()).then_some(script)
}

/// The words of a command line, without their quotes. `None`: there is more to it than one plain
/// command, or a quote is left open.
fn words(line: &str) -> Option<Vec<String>> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(open), _) if open == c => quote = None,
            // Between double quotes a backslash is one, but for these.
            (Some('"'), '\\') if chars.peek().is_some_and(|next| "\"\\$`\n".contains(*next)) => word.get_or_insert_default().extend(chars.next()),
            (None, '\\') => word.get_or_insert_default().push(chars.next()?),
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, ';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' | '#' | '\n') => return None,
            (None, _) if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(item: Value) -> (String, String) {
        let (_, name, summary) = tool_item(&item).expect("a step");
        (name, summary)
    }

    #[test]
    fn what_is_a_step_and_what_is_not() {
        assert_eq!(tool_item(&json!({"type": "commandExecution", "id": "i1", "command": "ls"})), Some(("i1".into(), "Bash".into(), "ls".into())));
        assert_eq!(step(json!({"type": "fileChange", "id": "i", "changes": [{"path": "src/a.rs"}, {"path": "src/b.rs"}]})), ("Edit".into(), "src/a.rs, src/b.rs".into()));
        assert_eq!(step(json!({"type": "mcpToolCall", "id": "i", "server": "notes", "tool": "find", "arguments": {"query": "drain"}})), ("mcp__notes__find".into(), "drain".into()));
        assert_eq!(step(json!({"type": "mcpToolCall", "id": "i", "server": "notes", "tool": "list", "arguments": {}})), ("mcp__notes__list".into(), "".into()));
        assert_eq!(step(json!({"type": "dynamicToolCall", "id": "i", "namespace": "docs", "tool": "open", "arguments": {"path": "a.md"}})), ("docs.open".into(), "a.md".into()));
        assert_eq!(step(json!({"type": "dynamicToolCall", "id": "i", "namespace": null, "tool": "open", "arguments": null})), ("open".into(), "".into()));
        assert_eq!(step(json!({"type": "imageView", "id": "i", "path": "/p/shot.png"})), ("Read".into(), "/p/shot.png".into()));
        // Summing the talk up is told as such (`Compaction`), and the rest is no doing of its own.
        for kind in ["agentMessage", "userMessage", "reasoning", "plan", "hookPrompt", COMPACTION, "sleep", "enteredReviewMode", "exitedReviewMode", "somethingNew"] {
            assert!(tool_item(&json!({"type": kind, "id": "i"})).is_none(), "{kind}");
        }
    }

    /// The Electron app's table (`commandLabel.test.ts`), and what Codex runs on Windows.
    #[test]
    fn a_command_shows_the_script_and_not_the_shell() {
        let node = r#"node -e "console.log('interrupt fixture tool started'); setTimeout(() => {}, 30000)""#;
        for (line, shown) in [
            ("/bin/zsh -lc 'git diff --stat'", "git diff --stat"),
            (r#"bash -c "printf \"%s\" hello; git status""#, r#"printf "%s" hello; git status"#),
            ("/usr/bin/fish --command 'rg TODO src | head -20'", "rg TODO src | head -20"),
            ("zsh -lc 'pwd\nls'", "pwd\nls"),
            (r#"/bin/bash -lc "node -e \"console.log('interrupt fixture tool started'); setTimeout(() => {}, 30000)\"""#, node),
            ("/bin/bash -lc 'cat package.json && cat tsconfig.json'", "cat package.json && cat tsconfig.json"),
            ("/bin/bash -lc ls", "ls"),
            ("bash --init-file x -o errexit -c 'ls -a'", "ls -a"),
            (r#"/bin/zsh -lc 'curl -H "Authorization: Bearer [REDACTED_SECRET]" https://example.com'"#, r#"curl -H "Authorization: Bearer [REDACTED_SECRET]" https://example.com"#),
            (r#""C:\\Program Files\\PowerShell\\7\\pwsh.exe" -NoProfile -Command 'Get-Content a.txt'"#, "Get-Content a.txt"),
        ] {
            assert_eq!(script(line), shown, "{line}");
        }
        // Any other command is its own text, and so is a shell with more to it than a script.
        for line in [
            "git status",
            node,
            "zsh script.sh",
            "zsh -lc 'echo $1' name value",
            "zsh -lc 'pwd'; git status",
            "zsh -lc 'unterminated",
            "bash -l -- -c ls",
            "bash -c ''",
            "bash -c",
            "pwsh -File build.ps1",
            "for i in 1 2 3; do sleep 8; echo tock $i; done",
            // Taking a secret out can take the backslash of a quote with it: where the script
            // ends is not known then.
            r#"/bin/zsh -lc "python3 -c 'token=[REDACTED_SECRET]"apiToken\"]; print(token)'""#,
        ] {
            assert_eq!(script(line), line);
        }
    }

    /// `web_search` among the Electron app's recordings: what it looks for is known at the end.
    #[test]
    fn a_web_search_says_at_the_end_what_it_looked_for() {
        let began = json!({"type": "webSearch", "id": "w", "query": "", "action": null, "results": null});
        assert_eq!(step(began), ("WebSearch".into(), "".into()));
        let ended = json!({"type": "webSearch", "id": "w", "query": "ticket prices", "action": {"type": "search", "query": "ticket prices", "queries": null},
            "results": [{"type": "text_result", "title": "Prices", "url": "https://example.com/a", "snippet": "…"}, {"url": "https://example.com/b"}, {"type": "other"}]});
        assert_eq!(tool_result(&ended), [
            AgentEvent::ToolAbout { id: "w".into(), summary: "ticket prices".into() },
            AgentEvent::ToolResult { id: "w".into(), output: "Prices\nhttps://example.com/a\n\nhttps://example.com/b".into(), is_error: false },
        ]);
        let about = |action: Value| looked_up(&json!({"query": "q", "action": action}));
        assert_eq!(about(json!({"type": "search", "queries": ["one", "two"]})), "one, two");
        assert_eq!(about(json!({"type": "openPage", "url": "https://example.com"})), "https://example.com");
        assert_eq!(about(json!({"type": "findInPage", "url": "https://example.com", "pattern": "refund"})), "refund on https://example.com");
        assert_eq!(about(json!({"type": "other"})), "q");
    }

    #[test]
    fn how_a_step_ended() {
        let end = |item: Value| match tool_result(&item).pop() {
            Some(AgentEvent::ToolResult { output, is_error, .. }) => (output, is_error),
            other => panic!("{other:?}"),
        };
        let command = |status: &str, code: Value, output: Value| end(json!({"type": "commandExecution", "id": "i", "command": "make", "status": status, "exitCode": code, "aggregatedOutput": output}));
        assert_eq!(command("completed", json!(0), json!("done")), ("done".into(), false));
        assert_eq!(command("completed", json!(2), json!("no rule")), ("no rule".into(), true));
        assert_eq!(command("declined", Value::Null, Value::Null), ("It was not allowed.".into(), true));
        let mcp = |status: &str, result: Value, error: Value| end(json!({"type": "mcpToolCall", "id": "i", "server": "s", "tool": "t", "arguments": {}, "status": status, "result": result, "error": error}));
        assert_eq!(mcp("completed", json!({"content": [{"type": "text", "text": "a"}, {"type": "image"}, {"type": "text", "text": "b"}], "structuredContent": {"a": 1}}), Value::Null), ("a\nb".into(), false));
        assert_eq!(mcp("completed", json!({"content": [], "structuredContent": {"a": 1}}), Value::Null), (r#"{"a":1}"#.into(), false));
        assert_eq!(mcp("failed", Value::Null, json!({"message": "no such note"})), ("no such note".into(), true));
        let dynamic = json!({"type": "dynamicToolCall", "id": "i", "tool": "t", "arguments": {}, "status": "completed", "success": false, "contentItems": [{"type": "inputText", "text": "closed"}]});
        assert_eq!(end(dynamic), ("closed".into(), true));
        let picture = json!({"type": "imageGeneration", "id": "i", "status": "completed", "result": "", "revisedPrompt": "A red fox", "savedPath": "/p/fox.png"});
        assert_eq!((tool_result(&picture).len(), end(picture)), (2, ("/p/fox.png".into(), false)));
        assert_eq!(tool_result(&json!({"type": "sleep", "id": "i"})), []);
    }
}
