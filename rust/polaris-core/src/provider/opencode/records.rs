//! OpenCode's own records of its sessions (`opencode.db`), as far as a turn goes by them: they are
//! read, never written.

use serde_json::{Value, json};

pub(super) fn database() -> std::path::PathBuf {
    crate::import::opencode_data_dir().join("opencode.db")
}

/// OpenCode's own records, to read.
pub(super) fn records() -> Option<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(database(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

/// Which of `sessions` still have work, by OpenCode's records ([`acp::Family`]). They are its
/// own account of it (`doorbell.ts` in its source): a session that is being worked on has
/// `time_suspended` set, one that is owed a round has its `doorbell` set, and both are written
/// with the work itself. A sub-agent that was started and has not begun has a job that runs;
/// `since` leaves out the jobs of sub-agents that an earlier turn left behind, which nothing
/// here will finish. `None`: the records are not laid out this way.
fn busy_in(db: &rusqlite::Connection, sessions: &[String], since: u64) -> Option<Vec<String>> {
    let sql = "select id from session_v2 where id in (select value from json_each(?1)) and (time_suspended is not null or doorbell = 1) \
               union select child_session_id from job where kind = 'subagent' and status = 'running' and time_created >= ?2 \
               and child_session_id is not null and session_id in (select value from json_each(?1))";
    let mut query = db.prepare(sql).ok()?;
    let busy = query.query_map(rusqlite::params![json!(sessions).to_string(), since as i64], |row| row.get::<_, String>(0)).ok()?;
    busy.collect::<Result<Vec<_>, _>>().ok()
}

pub(super) fn family_busy(sessions: &[String], since: u64) -> Option<Vec<String>> {
    busy_in(&records()?, sessions, since)
}

/// The records of an OpenCode on another machine are out of reach.
pub(super) fn unread(_sessions: &[String], _since: u64) -> Option<Vec<String>> {
    None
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
    Some((latest?, (prompt > 0.0).then(|| 100.0 * read / prompt)))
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
        assert_eq!(unread(&["s".to_owned()], 0), None);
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
