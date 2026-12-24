//! Chronological experiential memory: date-indexed retrieval complementary to
//! associative memory cues, plus a durable consolidation log.
//!
//! Experienced events already persist durably in the `events` table (input, due
//! timestamp, status, decision), so an interrupted consolidation cycle can never
//! lose experiential records. The `consolidation_log` table only records which
//! simulation days have been consolidated; missing days are distinguishable from
//! recorded ones and are never back-filled by inference.

use crate::db;
use crate::{Json, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

/// UTC day bounds [start, end) for a unix timestamp, in seconds.
pub fn day_bounds(timestamp: f64) -> (f64, f64) {
    let day = (timestamp / 86_400.0).floor() * 86_400.0;
    (day, day + 86_400.0)
}

/// UTC day label (YYYY-MM-DD) for a unix timestamp.
pub fn day_label(timestamp: f64) -> String {
    let secs = timestamp as i64;
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let _ = secs_of_day;
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", y, m, d)
}

pub fn ensure_chrono_schema(conn: &Connection) -> Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS consolidation_log (
            day TEXT PRIMARY KEY NOT NULL,
            completed_at REAL NOT NULL,
            event_count INTEGER NOT NULL
        )",
        [],
    )?;
    Ok(())
}

/// Record that a simulation day finished consolidation. Idempotent.
pub fn record_consolidation(conn: &Connection, day: &str, completed_at: f64, event_count: i64) -> Result<()> {
    ensure_chrono_schema(conn)?;
    conn.execute(
        "INSERT OR IGNORE INTO consolidation_log (day, completed_at, event_count) VALUES (?, ?, ?)",
        params![day, completed_at, event_count],
    )?;
    Ok(())
}

/// Consolidation record for a day, if that day was ever consolidated.
pub fn consolidation_status(conn: &Connection, day: &str) -> Result<Option<Json>> {
    ensure_chrono_schema(conn)?;
    let row = conn
        .query_row(
            "SELECT completed_at, event_count FROM consolidation_log WHERE day = ?",
            params![day],
            |r| Ok(json!({"day": day, "completed_at": r.get::<_, f64>(0)?, "event_count": r.get::<_, i64>(1)?})),
        )
        .optional()?;
    Ok(row)
}

/// Chronological view of recorded experiences whose event time falls in [from, to),
/// in simulation-time order. Reads only persisted events; never infers or fabricates.
pub fn chronological_events(conn: &Connection, from: f64, to: f64) -> Result<Vec<Json>> {
    let mut stmt = conn.prepare(
        "SELECT id, due, input, status, decision FROM events WHERE due >= ? AND due < ? ORDER BY due ASC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![from, to], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "at": r.get::<_, f64>(1)?,
                "day": day_label(r.get::<_, f64>(1)?),
                "input": r.get::<_, String>(2)?,
                "status": r.get::<_, String>(3)?,
                "decision": r.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<std::result::Result<Vec<Json>, _>>()?;
    Ok(rows)
}

/// Rolling chronological view: the most recent `days` full simulation days ending at `now`.
pub fn recent_days(conn: &Connection, now: f64, days: i64) -> Result<Vec<Json>> {
    let (_, end) = day_bounds(now);
    let start = end - 86_400.0 * days as f64;
    chronological_events(conn, start, end)
}

/// Open a runtime connection, ensure the chrono schema, and return the connection.
pub fn open_chrono(db_path: &std::path::Path) -> Result<Connection> {
    let conn = db::runtime_connection(db_path)?;
    ensure_chrono_schema(&conn)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::staged_transaction;

    fn mem_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT)",
        )
        .unwrap();
        conn
    }

    #[test]
    fn day_bounds_and_label() {
        // 2026-01-01T00:00:00Z = 1767225600
        let (start, end) = day_bounds(1_767_225_600.0);
        assert_eq!(start, 1_767_225_600.0);
        assert_eq!(end, start + 86_400.0);
        assert_eq!(day_label(1_767_225_600.0), "2026-01-01");
        assert_eq!(day_label(1_767_225_599.0), "2025-12-31");
    }

    #[test]
    fn chronological_retrieval_orders_and_scopes() {
        let conn = mem_db();
        staged_transaction(&conn, |c| {
            c.execute("INSERT INTO events (id, due, input, status, decision) VALUES ('e2', 200.0, '{}', 'resolved', '{\"reply\":\"second\"}')", [])?;
            c.execute("INSERT INTO events (id, due, input, status, decision) VALUES ('e1', 100.0, '{}', 'resolved', '{\"reply\":\"first\"}')", [])?;
            c.execute("INSERT INTO events (id, due, input, status) VALUES ('e3', 300.0, '{}', 'queued')", [])?;
            Ok(())
        })
        .unwrap();
        let events = chronological_events(&conn, 0.0, 250.0).unwrap();
        let ids: Vec<&str> = events.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["e1", "e2"]);
        assert_eq!(events[0]["decision"], json!("{\"reply\":\"first\"}"));
        // Outside the window: nothing fabricated.
        assert!(chronological_events(&conn, 400.0, 500.0).unwrap().is_empty());
    }

    #[test]
    fn consolidation_is_durable_and_idempotent() {
        let conn = mem_db();
        record_consolidation(&conn, "2026-01-01", 1_767_225_600.0, 3).unwrap();
        record_consolidation(&conn, "2026-01-01", 1_767_225_600.0, 3).unwrap();
        let status = consolidation_status(&conn, "2026-01-01").unwrap().unwrap();
        assert_eq!(status["event_count"], json!(3));
        // An unconsolidated day stays distinguishable from a recorded one.
        assert!(consolidation_status(&conn, "2026-01-02").unwrap().is_none());
    }
}
