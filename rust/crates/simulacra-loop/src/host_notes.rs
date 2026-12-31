//! Per-profile continuity and Daylight records, outside model decisions
//! (port of `golem_loop_modules/host_notes.py`).

use crate::{get_s, s, Json, LoopError, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection};
use serde_json::json;

pub const KINDS: [&str; 2] = ["continuity", "daylight"];

pub fn initialize(conn: &Connection) -> Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS host_notes (
            id TEXT PRIMARY KEY NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('continuity','daylight')),
            at TEXT NOT NULL,
            author TEXT NOT NULL,
            note TEXT NOT NULL
        )",
        [],
    )?;
    Ok(())
}

/// Append (or idempotently replay) one host note.
pub fn append_note(conn: &Connection, entry: &Json, now: DateTime<Utc>) -> Result<Json> {
    let Some(obj) = entry.as_object() else {
        return Err(LoopError::invalid("Host notes accept only id, kind, at, author and note"));
    };
    if obj.keys().any(|k| !["id", "kind", "at", "author", "note"].contains(&k.as_str())) {
        return Err(LoopError::invalid("Host notes accept only id, kind, at, author and note"));
    }
    let note_id = get_s(entry, "id").unwrap_or("");
    let author = get_s(entry, "author").unwrap_or("");
    let note = get_s(entry, "note").unwrap_or("");
    for (label, value, limit) in [("id", note_id, 160), ("author", author, 160), ("note", note, 16000)] {
        if value.trim().is_empty() || crate::char_len(value) > limit {
            return Err(LoopError::invalid(format!("Host note {label} must be text of at most {limit} characters")));
        }
    }
    let kind = get_s(entry, "kind").unwrap_or("");
    if !KINDS.contains(&kind) {
        return Err(LoopError::invalid("Host note kind must be continuity or daylight"));
    }
    let mut at: Option<String> = None;
    if let Some(raw) = entry.get("at") {
        let Some(text) = s(raw) else {
            return Err(LoopError::invalid("Host note timestamp must be ISO 8601 text with a timezone"));
        };
        let dt = crate::parse_event_time_str(text)?;
        at = Some(dt.to_rfc3339_opts(SecondsFormat::Micros, true));
    }
    if let Ok(previous) = conn.query_row(
        "SELECT kind, at, author, note FROM host_notes WHERE id=?",
        params![note_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
    ) {
        let same = previous.0 == kind && previous.2 == author && previous.3 == note && (at.is_none() || previous.1 == at.clone().unwrap());
        if !same {
            return Err(LoopError::invalid("Host note ID already exists with different contents"));
        }
        return Ok(json!({"id": note_id, "created": false}));
    }
    conn.execute(
        "INSERT INTO host_notes (id,kind,at,author,note) VALUES (?,?,?,?,?)",
        params![note_id, kind, at.unwrap_or_else(|| now.to_rfc3339_opts(SecondsFormat::Micros, true)), author, note],
    )?;
    Ok(json!({"id": note_id, "created": true}))
}

/// List notes of one kind, newest first.
pub fn list_notes(conn: &Connection, kind: &str, limit: i64) -> Result<Vec<Json>> {
    let mut rows = conn.prepare(
        "SELECT id, kind, at, author, note FROM host_notes WHERE kind=? ORDER BY at DESC, rowid DESC LIMIT ?",
    )?;
    let collected = rows
        .query_map(params![kind, limit], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "kind": r.get::<_, String>(1)?,
                "at": r.get::<_, String>(2)?,
                "author": r.get::<_, String>(3)?,
                "note": r.get::<_, String>(4)?,
            }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(collected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_list_notes() {
        let conn = Connection::open_in_memory().unwrap();
        initialize(&conn).unwrap();
        let now = Utc::now();
        let entry = json!({"id": "n1", "kind": "continuity", "author": "host", "note": "She mentioned the fair."});
        let res = append_note(&conn, &entry, now).unwrap();
        assert_eq!(res["created"], json!(true));
        // identical replay is idempotent
        let res = append_note(&conn, &entry, now).unwrap();
        assert_eq!(res["created"], json!(false));
        // conflicting replay fails
        let conflict = json!({"id": "n1", "kind": "continuity", "author": "host", "note": "different"});
        assert!(append_note(&conn, &conflict, now).is_err());
        assert!(append_note(&conn, &json!({"id": "n2", "kind": "bogus", "author": "h", "note": "n"}), now).is_err());
        assert!(append_note(&conn, &json!({"id": "n3", "kind": "daylight", "author": "h", "note": "n", "at": "2024-01-01T00:00:00"}), now).is_err());
        let notes = list_notes(&conn, "continuity", 20).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["note"], json!("She mentioned the fair."));
    }
}
