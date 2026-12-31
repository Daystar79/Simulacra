//! Durable operator queue-tracking and audit records, outside character decisions.
//!
//! Lets daemons (including kill-prone mobile runtimes) persist consecutive failure
//! counts, parked flags, and explicit operator `retry` / `clear` actions without
//! mutating the `events` ledger, marking turns resolved, or inventing replies.

use crate::{Json, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

pub fn initialize(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS operator_queue_state (
            event_id TEXT PRIMARY KEY NOT NULL,
            failures INTEGER NOT NULL DEFAULT 0,
            parked INTEGER NOT NULL DEFAULT 0,
            last_stage TEXT NOT NULL DEFAULT '',
            last_error TEXT NOT NULL DEFAULT '',
            last_job_id TEXT,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS operator_actions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            action TEXT NOT NULL,
            event_id TEXT,
            actor TEXT NOT NULL,
            reason TEXT NOT NULL,
            last_error TEXT,
            at TEXT NOT NULL
        );",
    )?;
    Ok(())
}

fn fmt_now(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Micros, true)
}

pub fn record_failure(
    conn: &Connection,
    event_id: &str,
    stage: &str,
    error: &str,
    job_id: &str,
    park_limit: u32,
    now: DateTime<Utc>,
) -> Result<Json> {
    initialize(conn)?;
    let prev: Option<i64> = conn
        .query_row(
            "SELECT failures FROM operator_queue_state WHERE event_id=?",
            params![event_id],
            |r| r.get(0),
        )
        .optional()?;
    let failures = prev.unwrap_or(0) + 1;
    let parked = i64::from(failures >= park_limit.max(1) as i64);
    let updated_at = fmt_now(now);
    conn.execute(
        "INSERT INTO operator_queue_state (event_id, failures, parked, last_stage, last_error, last_job_id, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(event_id) DO UPDATE SET
           failures=excluded.failures,
           parked=excluded.parked,
           last_stage=excluded.last_stage,
           last_error=excluded.last_error,
           last_job_id=excluded.last_job_id,
           updated_at=excluded.updated_at",
        params![event_id, failures, parked, stage, error, job_id, updated_at],
    )?;
    Ok(json!({
        "event_id": event_id,
        "failures": failures,
        "parked": parked != 0,
        "last_stage": stage,
        "last_error": error,
        "last_job_id": job_id,
        "updated_at": updated_at,
    }))
}

pub fn record_success(conn: &Connection, event_id: &str) -> Result<()> {
    initialize(conn)?;
    conn.execute(
        "DELETE FROM operator_queue_state WHERE event_id=?",
        params![event_id],
    )?;
    Ok(())
}

pub fn is_parked(conn: &Connection, event_id: &str) -> Result<bool> {
    initialize(conn)?;
    let parked: Option<i64> = conn
        .query_row(
            "SELECT parked FROM operator_queue_state WHERE event_id=?",
            params![event_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(parked.unwrap_or(0) != 0)
}

/// Unpark an event for retry and record the explicit operator action.
/// Never modifies the core `events` table or marks a turn resolved.
pub fn retry_event(
    conn: &Connection,
    event_id: &str,
    actor: &str,
    reason: &str,
    now: DateTime<Utc>,
) -> Result<Json> {
    initialize(conn)?;
    let at = fmt_now(now);
    let last_error: Option<String> = conn
        .query_row(
            "SELECT last_error FROM operator_queue_state WHERE event_id=?",
            params![event_id],
            |r| r.get(0),
        )
        .optional()?;
    let updated = conn.execute(
        "UPDATE operator_queue_state SET parked=0, updated_at=? WHERE event_id=?",
        params![at, event_id],
    )?;
    conn.execute(
        "INSERT INTO operator_actions (action, event_id, actor, reason, last_error, at)
         VALUES ('retry', ?, ?, ?, ?, ?)",
        params![event_id, actor, reason, last_error, at],
    )?;
    Ok(json!({
        "ok": updated > 0,
        "event_id": event_id,
        "resolved": false,
        "at": at,
    }))
}

/// Clear parked tracking for one event (or all) and record the operator action.
/// Never marks any `events` row resolved and never fabricates a reply.
pub fn clear_parked(
    conn: &Connection,
    event_id: Option<&str>,
    actor: &str,
    reason: &str,
    now: DateTime<Utc>,
) -> Result<Json> {
    initialize(conn)?;
    let at = fmt_now(now);
    let (cleared, last_error) = match event_id {
        Some(eid) => {
            let err: Option<String> = conn
                .query_row(
                    "SELECT last_error FROM operator_queue_state WHERE event_id=?",
                    params![eid],
                    |r| r.get(0),
                )
                .optional()?;
            let n = conn.execute(
                "DELETE FROM operator_queue_state WHERE event_id=?",
                params![eid],
            )?;
            (n, err)
        }
        None => {
            let n = conn.execute("DELETE FROM operator_queue_state", [])?;
            (n, None)
        }
    };
    conn.execute(
        "INSERT INTO operator_actions (action, event_id, actor, reason, last_error, at)
         VALUES ('clear', ?, ?, ?, ?, ?)",
        params![event_id, actor, reason, last_error, at],
    )?;
    Ok(json!({
        "ok": true,
        "cleared": cleared,
        "resolved": false,
        "at": at,
        "note": "tracking cleared as explicit operator action; core DB event was NOT marked resolved and no reply was fabricated",
    }))
}

pub fn snapshot(conn: &Connection, action_limit: i64) -> Result<Json> {
    initialize(conn)?;
    let mut stmt = conn.prepare(
        "SELECT event_id, failures, parked, last_stage, last_error, last_job_id, updated_at
         FROM operator_queue_state ORDER BY updated_at DESC",
    )?;
    let entries: Vec<Json> = stmt
        .query_map([], |r| {
            Ok(json!({
                "event_id": r.get::<_, String>(0)?,
                "failures": r.get::<_, i64>(1)?,
                "parked": r.get::<_, i64>(2)? != 0,
                "last_stage": r.get::<_, String>(3)?,
                "last_error": r.get::<_, String>(4)?,
                "last_job_id": r.get::<_, Option<String>>(5)?,
                "updated_at": r.get::<_, String>(6)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut astmt = conn.prepare(
        "SELECT id, action, event_id, actor, reason, last_error, at
         FROM operator_actions ORDER BY id DESC LIMIT ?",
    )?;
    let actions: Vec<Json> = astmt
        .query_map(params![action_limit.max(1)], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "action": r.get::<_, String>(1)?,
                "event_id": r.get::<_, Option<String>>(2)?,
                "actor": r.get::<_, String>(3)?,
                "reason": r.get::<_, String>(4)?,
                "last_error": r.get::<_, Option<String>>(5)?,
                "at": r.get::<_, String>(6)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    Ok(json!({
        "entries": entries,
        "tester_actions": actions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_state_and_operator_actions_persist_honestly() {
        let dir = std::env::temp_dir().join(format!("op_queue_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("synthetic.sqlite3");

        let now = Utc::now();
        {
            let conn = Connection::open(&db).unwrap();
            let e1 = record_failure(&conn, "evt-1", "resolve", "boom-1", "job-1", 2, now).unwrap();
            assert_eq!(e1["parked"], json!(false));
            let e2 = record_failure(&conn, "evt-1", "resolve", "boom-2", "job-2", 2, now).unwrap();
            assert_eq!(e2["parked"], json!(true));
            assert_eq!(e2["failures"], json!(2));
        }

        // Simulate process kill + restart by reopening from disk.
        {
            let conn = Connection::open(&db).unwrap();
            assert!(is_parked(&conn, "evt-1").unwrap());
            let r = retry_event(&conn, "evt-1", "tester", "manual retry", now).unwrap();
            assert_eq!(r["resolved"], json!(false));
            assert!(!is_parked(&conn, "evt-1").unwrap());

            let c = clear_parked(&conn, Some("evt-1"), "tester", "manual clear", now).unwrap();
            assert_eq!(c["cleared"], json!(1));
            assert_eq!(c["resolved"], json!(false));
            let snap = snapshot(&conn, 10).unwrap();
            assert_eq!(snap["entries"].as_array().unwrap().len(), 0);
            assert_eq!(snap["tester_actions"].as_array().unwrap().len(), 2);
            assert_eq!(snap["tester_actions"][0]["last_error"], json!("boom-2"));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
