//! OpenCode's own records of its sessions (`opencode.db`), as far as a turn goes by them: they are
//! read, never written.

use crate::background::{Kind, Outcome, Report, Work};
use crate::provider::acp::Standing;
use crate::provider::short;
use serde_json::{Value, json};

pub(super) fn database() -> std::path::PathBuf {
    crate::import::opencode_data_dir().join("opencode.db")
}

/// OpenCode's own records, to read.
pub(super) fn records() -> Option<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(database(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

/// Which of `sessions` still have work, by OpenCode's records ([`crate::provider::acp::Family`]).
/// They are its own account of it (`doorbell.ts` in its source): a session that is being worked on
/// has `time_suspended` set, one that is owed a round has its `doorbell` set, and both are written
/// with the work itself. A sub-agent that was started and has not begun has a job that runs;
/// `since` leaves out the jobs that an earlier program left behind, which nothing here will
/// finish. `None`: the records are not laid out this way.
fn busy_in(db: &rusqlite::Connection, sessions: &[String], since: u64) -> Option<Vec<String>> {
    let sql = "select id from session_v2 where id in (select value from json_each(?1)) and (time_suspended is not null or doorbell = 1) \
               union select child_session_id from job where kind = 'subagent' and status = 'running' and time_created >= ?2 \
               and child_session_id is not null and session_id in (select value from json_each(?1))";
    let mut query = db.prepare(sql).ok()?;
    let busy = query.query_map(rusqlite::params![json!(sessions).to_string(), since as i64], |row| row.get::<_, String>(0)).ok()?;
    busy.collect::<Result<Vec<_>, _>>().ok()
}

/// What a session has going in the background: a job stands in the records for as long as it runs.
fn work_in(db: &rusqlite::Connection, session: &str, since: u64) -> Option<Vec<Work>> {
    let sql = "select id, kind, child_session_id, title, recovery from job where session_id = ?1 and status = 'running' and time_created >= ?2 order by time_created";
    let mut query = db.prepare(sql).ok()?;
    let jobs = query.query_map(rusqlite::params![session, since as i64], |row| {
        let (id, kind): (String, String) = (row.get(0)?, row.get(1)?);
        let (child, title, more): (Option<String>, Option<String>, Option<String>) = (row.get(2)?, row.get(3)?, row.get(4)?);
        let more: Value = more.and_then(|more| serde_json::from_str(&more).ok()).unwrap_or_default();
        let about = |key: &str| short(more[key].as_str().or(title.as_deref()).unwrap_or_default(), 200);
        Ok(match kind.as_str() {
            "subagent" => {
                let session = child.or_else(|| more["childSessionID"].as_str().map(str::to_owned)).unwrap_or(id);
                Work { id: session.clone(), kind: Kind::Subagent, about: about("description"), call: Some(session) }
            }
            "shell" => Work { id, kind: Kind::Command, about: about("command"), call: None },
            _ => Work { id, kind: Kind::Other, about: about("description"), call: None },
        })
    });
    jobs.ok()?.collect::<Result<Vec<_>, _>>().ok()
}

/// How it stands with `sessions`, the first of which is the turn's own.
fn standing_in(db: &rusqlite::Connection, sessions: &[String], since: u64) -> Option<Standing> {
    Some(Standing { busy: busy_in(db, sessions, since)?, work: work_in(db, sessions.first()?, since)? })
}

pub(super) fn standing(sessions: &[String], since: u64) -> Option<Standing> {
    standing_in(&records()?, sessions, since)
}

/// What a session was told of work in the background that is over: a message that OpenCode writes
/// itself, with the work's result. It lies in the session's inbox for a moment before that.
fn reports_in(db: &rusqlite::Connection, session: &str, since: u64) -> Option<Vec<Report>> {
    let sql = "select data, time_created from session_message where session_id = ?1 and type = 'synthetic' and time_created >= ?2 \
               union all select payload, time_created from session_inbox where session_id = ?1 and type = 'synthetic' and time_created >= ?2 \
               order by 2";
    let mut query = db.prepare(sql).ok()?;
    let told = query.query_map(rusqlite::params![session, since as i64], |row| row.get::<_, String>(0)).ok()?;
    Some(told.filter_map(|told| report_of(&serde_json::from_str(&told.ok()?).ok()?)).collect())
}

/// `None`: some other message of its own ("The previous turn was interrupted by a restart.").
fn report_of(told: &Value) -> Option<Report> {
    let of = &told["metadata"];
    let kind = match of["source"].as_str()? {
        "shell" => Kind::Command,
        "subagent" => Kind::Subagent,
        _ => Kind::Other,
    };
    let code = of["exit"].as_i64().filter(|_| kind == Kind::Command);
    let outcome = match of["state"].as_str() {
        Some("completed") if code.is_none_or(|code| code == 0) => Outcome::Completed,
        Some("completed" | "error" | "failed") => Outcome::Failed,
        Some("cancelled") => Outcome::Stopped,
        _ => Outcome::Unknown,
    };
    Some(Report { kind, about: short(told["description"].as_str().unwrap_or_default(), 200), outcome, code })
}

pub(super) fn reports(session: &str, since: u64) -> Vec<Report> {
    records().and_then(|db| reports_in(&db, session, since)).unwrap_or_default()
}

/// What went wrong, where the last turn of a session since then failed: OpenCode notes the end of
/// each with what it came to.
fn failed_in(db: &rusqlite::Connection, session: &str, since: u64) -> Option<String> {
    let sql = "select data from session_message where session_id = ?1 and type = 'idle' and time_created >= ?2 order by seq desc limit 1";
    let end: String = db.query_row(sql, rusqlite::params![session, since as i64], |row| row.get(0)).ok()?;
    let end: Value = serde_json::from_str(&end).ok()?;
    let why = &end["error"];
    (end["outcome"] == "failed").then(|| short(why["message"].as_str().or(why["type"].as_str()).unwrap_or("the turn failed"), 400))
}

pub(super) fn failed(session: &str, since: u64) -> Option<String> {
    failed_in(&records()?, session, since)
}

/// A session's cost with that of the sessions its subagents ran in, which is what OpenCode
/// reports as the session's.
pub(super) fn family_cost(db: &rusqlite::Connection, session: &str) -> Option<f64> {
    let sql = "with recursive family(id) as (select ?1 union all select s.id from session_v2 s join family f on s.parent_id = f.id) \
               select sum(cost) from session_v2 where id in (select id from family)";
    db.query_row(sql, [session], |row| row.get::<_, Option<f64>>(0)).ok().flatten()
}

/// The tokens a session and those of its subagents have taken in and put out so far.
pub(super) fn family_tokens(db: &rusqlite::Connection, session: &str) -> Option<(u64, u64)> {
    let sql = "with recursive family(id) as (select ?1 union all select s.id from session_v2 s join family f on s.parent_id = f.id) \
               select sum(tokens_input), sum(tokens_output) from session_v2 where id in (select id from family)";
    let (input, output) = db.query_row(sql, [session], |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?))).ok()?;
    Some((input? as u64, output? as u64))
}

/// OpenCode 2.x can omit step_finish from stdout. Read completed assistant
/// messages from its local session, newest first, without writing to the database.
pub(super) fn session_context(path: &std::path::Path, session: &str, started_at: u64) -> Option<(Value, Option<f64>)> {
    let db = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    read_session_context(&db, session, started_at)
}

fn read_session_context(db: &rusqlite::Connection, session: &str, started_at: u64) -> Option<(Value, Option<f64>)> {
    let mut stmt = db.prepare("select data from session_message where session_id = ?1 and type = 'assistant' order by seq desc").ok()?;
    let rows = stmt.query_map([session], |row| row.get::<_, String>(0)).ok()?;
    let mut latest = None;
    let (mut prompt, mut read) = (0.0, 0.0);
    for row in rows {
        let Ok(message) = serde_json::from_str::<Value>(&row.ok()?) else { continue };
        let tokens = &message["tokens"];
        let Some(input) = tokens["input"].as_u64() else { continue };
        let cached = tokens["cache"]["read"].as_u64().unwrap_or_default() as f64;
        read += cached;
        prompt += input as f64 + cached + tokens["cache"]["write"].as_u64().unwrap_or_default() as f64;
        if latest.is_none() && message["time"]["created"].as_u64().is_some_and(|created| created >= started_at) {
            latest = Some(message);
        }
    }
    Some((latest?, (prompt > 0.0).then_some(100.0 * read / prompt)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_has_work_for_as_long_as_opencodes_records_say() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("create table session_v2 (id text, parent_id text, time_suspended integer, doorbell integer);
            create table job (id text, session_id text, child_session_id text, kind text, status text, time_created integer);
            insert into session_v2 values ('s', null, null, 0), ('working', 's', 1798402739362, 0), ('rung', 's', null, 1), ('done', 's', null, 0), ('stranger', null, 1798402739362, 0);
            insert into job values ('begun', 's', 'begun', 'subagent', 'running', 2000), ('left-behind', 's', 'left-behind', 'subagent', 'running', 500),
                ('shell', 's', 'shell', 'shell', 'running', 2000), ('over', 's', 'over', 'subagent', 'completed', 2000);").unwrap();
        let busy = |sessions: &[&str]| {
            let mut busy = busy_in(&db, &sessions.iter().map(|session| session.to_string()).collect::<Vec<_>>(), 1000).unwrap();
            busy.sort();
            busy
        };
        // Being worked on, owed a round, or started in this turn and not begun.
        assert_eq!(busy(&["s", "working", "rung", "done"]), ["begun", "rung", "working"]);
        // Only what was asked about: another session's work is not this turn's.
        assert_eq!((busy(&["done"]), busy(&["s"])), (vec![], vec!["begun".to_owned()]));
        // Records laid out another way are not read at all.
        assert_eq!(busy_in(&rusqlite::Connection::open_in_memory().unwrap(), &["s".to_owned()], 0), None);
    }

    /// The rows as OpenCode 2.6.7 wrote them.
    #[test]
    fn what_runs_in_the_background_and_what_came_of_it_are_in_the_records() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("create table session_v2 (id text, time_suspended integer, doorbell integer);
            create table job (id text, session_id text, child_session_id text, kind text, title text, status text, recovery text, time_created integer);
            create table session_message (session_id text, type text, seq integer, time_created integer, data text);
            create table session_inbox (session_id text, type text, payload text, time_created integer);").unwrap();
        for (id, child, kind, title, recovery, created) in [
            ("sh_1", None, "shell", "ping -n 20 127.0.0.1", json!({"kind": "shell", "sessionID": "s", "shellID": "sh_1", "command": "ping -n 20\n127.0.0.1"}), 2000),
            ("job_2", Some("ses_kid"), "subagent", "Read the tide table", json!({"kind": "subagent", "childSessionID": "ses_kid", "agent": "Explore", "description": "Read the tide table"}), 1500),
            ("job_3", None, "codemode", "Count the piers", Value::Null, 2500),
            // A program that was killed left it like that, and nothing will end it.
            ("sh_0", None, "shell", "ping -n 300 127.0.0.1", Value::Null, 900),
        ] {
            db.execute("insert into job values (?1, 's', ?2, ?3, ?4, 'running', ?5, ?6)", rusqlite::params![id, child, kind, title, recovery.to_string(), created]).unwrap();
        }
        let work = |id: &str, kind, about: &str, call: Option<&str>| Work { id: id.into(), kind, about: about.into(), call: call.map(str::to_owned) };
        let all = vec![work("ses_kid", Kind::Subagent, "Read the tide table", Some("ses_kid")), work("sh_1", Kind::Command, "ping -n 20 127.0.0.1", None), work("job_3", Kind::Other, "Count the piers", None)];
        assert_eq!(standing_in(&db, &["s".to_owned()], 1000), Some(Standing { busy: vec!["ses_kid".to_owned()], work: all }));
        assert_eq!(work_in(&db, "ses_kid", 1000), Some(vec![]));

        let said = |table: &str, kind: &str, at: i64, data: Value| {
            let sql = match table {
                "inbox" => "insert into session_inbox values ('s', ?1, ?3, ?2)",
                _ => "insert into session_message values ('s', ?1, ?2, ?2, ?3)",
            };
            db.execute(sql, rusqlite::params![kind, at, data.to_string()]).unwrap();
        };
        let shell = |state: &str, exit: Value| json!({"metadata": {"source": "shell", "shellID": "sh_1", "jobID": "sh_1", "state": state, "truncated": false, "exit": exit, "outputLength": 527}, "text": "<background-result>", "description": "npm run build"});
        said("message", "synthetic", 900, shell("completed", json!(0)));
        said("message", "synthetic", 2100, shell("completed", json!(3)));
        said("message", "synthetic", 2200, shell("cancelled", Value::Null));
        // Its other messages to itself are no reports, and neither is what the user says.
        said("message", "synthetic", 2300, json!({"metadata": {"notice": "restart"}, "text": "The server restarted while you were working.", "description": "Continuing after restart"}));
        said("message", "synthetic", 2400, json!({"text": "Your previous response had no visible output."}));
        said("inbox", "user", 2500, json!({"text": "What is 2+3?", "files": []}));
        said("inbox", "synthetic", 2600, json!({"metadata": {"source": "subagent", "childID": "ses_kid", "agent": "Explore", "state": "completed"}, "text": "<background-result>", "description": "Read the tide table"}));
        let report = |kind, about: &str, outcome, code| Report { kind, about: about.into(), outcome, code };
        assert_eq!(reports_in(&db, "s", 1000).unwrap(), [
            report(Kind::Command, "npm run build", Outcome::Failed, Some(3)),
            report(Kind::Command, "npm run build", Outcome::Stopped, None),
            report(Kind::Subagent, "Read the tide table", Outcome::Completed, None),
        ]);

        said("message", "idle", 2700, json!({"outcome": "failed", "error": {"type": "empty-response", "message": "Response remained empty after two continuations"}}));
        assert_eq!((failed_in(&db, "s", 1000).as_deref(), failed_in(&db, "s", 2800)), (Some("Response remained empty after two continuations"), None));
        said("message", "idle", 2900, json!({"outcome": "interrupted"}));
        assert_eq!(failed_in(&db, "s", 1000), None, "only the last one counts");
    }

    #[test]
    fn reads_current_context_and_session_cache_rate() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("create table session_message (session_id text, type text, seq integer, data text)").unwrap();
        for (seq, created, input, read, write) in [(1, 100, 50, 30, 20), (2, 200, 60, 40, 0)] {
            let message = json!({"time": {"created": created}, "tokens": {"input": input, "cache": {"read": read, "write": write}}});
            db.execute("insert into session_message values ('session', 'assistant', ?1, ?2)", rusqlite::params![seq, message.to_string()]).unwrap();
        }
        let (latest, rate) = read_session_context(&db, "session", 150).unwrap();
        assert_eq!(latest["tokens"]["input"], 60);
        assert_eq!(rate, Some(35.0));
        assert!(read_session_context(&db, "session", 201).is_none());
    }
}
