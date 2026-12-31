//! Duration-based activity lifecycle: start, complete, interrupt, resume,
//! extend (port of `golem_loop_modules/activities.py`).

use simulacra_memory::learning::{expectation_dimensions, scores};
use crate::topic_key;
use crate::{get_i, get_s, i, s, Json, LoopError, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

/// The active or due activity, with parsed data, or None.
pub fn active_activity(conn: &Connection) -> Result<Option<Json>> {
    let row = conn
        .query_row(
            "SELECT * FROM activities WHERE status IN ('active','due') ORDER BY started_at LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>("id")?,
                    r.get::<_, String>("kind")?,
                    r.get::<_, String>("status")?,
                    r.get::<_, String>("state")?,
                    r.get::<_, String>("started_at")?,
                    r.get::<_, String>("due_at")?,
                    r.get::<_, i64>("duration_seconds")?,
                    r.get::<_, Option<String>>("ended_at")?,
                    r.get::<_, String>("start_event_id")?,
                    r.get::<_, Option<String>>("due_event_id")?,
                    r.get::<_, Option<String>>("end_event_id")?,
                    r.get::<_, i64>("revision")?,
                    r.get::<_, String>("data")?,
                ))
            },
        )
        .optional()?;
    Ok(row.map(|(id, kind, status, state, started_at, due_at, duration_seconds, ended_at, start_event_id, due_event_id, end_event_id, revision, data)| {
        let mut obj = Map::new();
        obj.insert("id".to_string(), json!(id));
        obj.insert("kind".to_string(), json!(kind));
        obj.insert("status".to_string(), json!(status));
        obj.insert("state".to_string(), json!(state));
        obj.insert("started_at".to_string(), json!(started_at));
        obj.insert("due_at".to_string(), json!(due_at));
        obj.insert("duration_seconds".to_string(), json!(duration_seconds));
        obj.insert("ended_at".to_string(), json!(ended_at));
        obj.insert("start_event_id".to_string(), json!(start_event_id));
        obj.insert("due_event_id".to_string(), json!(due_event_id));
        obj.insert("end_event_id".to_string(), json!(end_event_id));
        obj.insert("revision".to_string(), json!(revision));
        obj.insert("data".to_string(), serde_json::from_str(&data).unwrap_or(Json::Object(Map::new())));
        Json::Object(obj)
    }))
}

/// Schedule (or verify) the due event for an activity.
pub fn schedule_activity_due(conn: &Connection, activity_id: &str, kind: &str, at: &str, revision: i64) -> Result<String> {
    let due_id = format!("activity:{activity_id}:due:{revision}");
    let saved = conn.query_row("SELECT data FROM activities WHERE id=?", params![activity_id], |r| {
        r.get::<_, String>(0)
    }).optional()?;
    let data: Json = saved.map(|d| serde_json::from_str(&d).unwrap_or(Json::Object(Map::new()))).unwrap_or(Json::Object(Map::new()));
    let mut event = Map::new();
    event.insert("id".to_string(), json!(due_id));
    event.insert("kind".to_string(), json!("plan"));
    event.insert("at".to_string(), json!(at));
    event.insert("activity_due".to_string(), json!(activity_id));
    let mut context = format!("The planned {kind} period has reached its scheduled end.");
    if let Some(action) = get_s(&data, "action") {
        if !action.trim().is_empty() {
            context += &format!(" Planned action: {action}");
        }
    }
    if let Some(expected) = get_s(&data, "expected_outcome") {
        if !expected.trim().is_empty() {
            context += &format!(" Expected outcome: {expected}");
        }
    }
    event.insert("context".to_string(), json!(context));
    if let Some(topic) = data.get("topic").and_then(s) {
        if !topic.trim().is_empty() {
            event.insert("topic".to_string(), json!(topic_key(&json!(topic))?));
            if let Some(exp) = data.get("expectation") {
                event.insert("expectation".to_string(), Value::Object(scores(exp)?));
            }
            if let Some(ctx) = data.get("expectation_context") {
                expectation_dimensions(&data, None)?;
                event.insert("expectation_context".to_string(), ctx.clone());
            }
        }
    }
    let event_json = Json::Object(event);
    let row = conn.query_row("SELECT input FROM events WHERE id=?", params![&due_id], |r| {
        r.get::<_, String>(0)
    }).optional()?;
    if let Some(input) = row {
        let saved_event: Json = serde_json::from_str(&input)?;
        if saved_event != event_json {
            return Err(LoopError::invalid(format!("Activity due event ID collision: {due_id}")));
        }
    } else {
        conn.execute(
            "INSERT INTO events (id,due,input) VALUES (?,?,?)",
            params![&due_id, crate::py_timestamp(crate::parse_event_time_str(at)?), serde_json::to_string(&event_json)?],
        )?;
    }
    conn.execute("UPDATE activities SET due_event_id=? WHERE id=?", params![&due_id, activity_id])?;
    Ok(due_id)
}

pub fn missed_activity_completion(conn: &Connection) -> Result<Option<Json>> {
    let row = conn
        .query_row(
            "SELECT a.id, a.kind, a.due_at, a.revision FROM activities a JOIN events e ON e.id = a.due_event_id WHERE a.status='due' AND e.status='resolved' ORDER BY a.started_at LIMIT 1",
            [],
            |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "kind": r.get::<_, String>(1)?,
                    "due_at": r.get::<_, String>(2)?,
                    "revision": r.get::<_, i64>(3)?,
                }))
            },
        )
        .optional()?;
    Ok(row)
}

/// Requeue a legacy activity whose due turn resolved without closing it.
pub fn recover_missed_activity_completion(conn: &Connection, history: &Json) -> Result<()> {
    let Some(row) = missed_activity_completion(conn)? else { return Ok(()) };
    let mut at = crate::parse_event_time_str(get_s(&row, "due_at").unwrap_or(""))?;
    if let Some(last) = get_s(history, "last_event_at") {
        let last_dt = crate::parse_event_time_str(last)?;
        if last_dt > at {
            at = last_dt;
        }
    }
    let revision = get_i(&row, "revision").unwrap_or(1) + 1;
    conn.execute(
        "UPDATE activities SET status='active',due_at=?,revision=? WHERE id=?",
        params![crate::py_isoformat(at), revision, get_s(&row, "id").unwrap_or("")],
    )?;
    schedule_activity_due(conn, get_s(&row, "id").unwrap_or(""), get_s(&row, "kind").unwrap_or(""), &crate::py_isoformat(at), revision)?;
    Ok(())
}

/// Persist a selected duration activity and its scheduled transition atomically.
pub fn apply_activity_decision(conn: &Connection, activity: &Json, event_id: &str, at: &str) -> Result<Json> {
    let Some(_activity_obj) = activity.as_object() else {
        return Err(LoopError::invalid("Decision activity must be an object"));
    };
    let op = get_s(activity, "op").unwrap_or("");
    if !["start", "complete", "interrupt", "resume", "extend"].contains(&op) {
        return Err(LoopError::invalid("Activity op must be start, complete, interrupt, resume, or extend"));
    }
    let at_dt = crate::parse_event_time_str(at)?;
    let at_iso = crate::py_isoformat(at_dt);
    if op == "start" {
        let activity_id = get_s(activity, "id").unwrap_or("");
        let kind = get_s(activity, "kind").unwrap_or("");
        let state = get_s(activity, "state").unwrap_or("");
        let seconds = get_i(activity, "duration_seconds");
        if activity_id.trim().is_empty() || kind.trim().is_empty() {
            return Err(LoopError::invalid("Starting an activity requires stable id and kind strings"));
        }
        if !["awake", "resting", "sleeping"].contains(&state) {
            return Err(LoopError::invalid("Activity state must be awake, resting, or sleeping"));
        }
        if !matches!(seconds, Some(n) if n >= 1) {
            return Err(LoopError::invalid("Activity duration_seconds must be a positive integer"));
        }
        if conn
            .query_row("SELECT 1 FROM activities WHERE status IN ('active','due')", [], |r| r.get::<_, i64>(0))
            .is_ok()
        {
            return Err(LoopError::invalid("An activity is already active; interrupt or complete it first"));
        }
        if conn
            .query_row("SELECT 1 FROM activities WHERE id = ?", params![activity_id], |r| r.get::<_, i64>(0))
            .is_ok()
        {
            return Err(LoopError::invalid(format!(
                "Activity id {activity_id:?} already exists; choose a new unique id or omit activity.id"
            )));
        }
        let due_at = crate::py_isoformat(at_dt + chrono::Duration::seconds(seconds.unwrap()));
        let data = activity.get("data").cloned().unwrap_or(Json::Object(Map::new()));
        if !data.is_object() {
            return Err(LoopError::invalid("Activity data must be an object"));
        }
        for field in ["action", "expected_outcome"] {
            if let Some(v) = data.get(field) {
                if !matches!(s(v), Some(t) if !t.trim().is_empty()) {
                    return Err(LoopError::invalid(format!("Activity data {field} must be nonempty text")));
                }
            }
        }
        if data.get("expectation").is_some() || data.get("expectation_context").is_some() {
            if data.get("topic").is_none() {
                return Err(LoopError::invalid("Activity expectations require an activity data topic"));
            }
        }
        if let Some(topic) = data.get("topic") {
            topic_key(topic)?;
        }
        let effects = data.get("effects").cloned().unwrap_or(Json::Object(Map::new()));
        if !effects.is_object() {
            return Err(LoopError::invalid("Activity effects must be an object"));
        }
        if let Some(effects_obj) = effects.as_object() {
            if effects_obj.keys().any(|k| k != "food_intake") {
                return Err(LoopError::invalid("Activity effects currently support food_intake only"));
            }
            if let Some(food) = effects_obj.get("food_intake") {
                if !matches!(i(food), Some(n) if (0..=100).contains(&n)) {
                    return Err(LoopError::invalid("Activity food_intake must be an integer from 0 to 100"));
                }
            }
        }
        conn.execute(
            "INSERT INTO activities (id,kind,status,state,started_at,due_at,duration_seconds,start_event_id,revision,data) VALUES (?,?, 'active', ?,?,?,?,?,1,?)",
            params![activity_id, kind, state, &at_iso, &due_at, seconds.unwrap(), event_id, serde_json::to_string(&data)?],
        )?;
        schedule_activity_due(conn, activity_id, kind, &due_at, 1)?;
        return Ok(json!({"state": state, "op": op, "activity_id": activity_id}));
    }

    let activity_id = get_s(activity, "id").unwrap_or("");
    let row = conn
        .query_row("SELECT * FROM activities WHERE id=?", params![activity_id], |r| {
            Ok((
                r.get::<_, String>("status")?,
                r.get::<_, String>("state")?,
                r.get::<_, Option<String>>("due_event_id")?,
                r.get::<_, i64>("revision")?,
                r.get::<_, String>("kind")?,
                r.get::<_, String>("data")?,
            ))
        })
        .optional()?;
    let Some((status, row_state, due_event_id, revision, row_kind, row_data)) = row else {
        return Err(LoopError::invalid("Unknown activity id"));
    };
    let mut next_state = get_s(activity, "state").unwrap_or("awake").to_string();
    if row_state == "sleeping" && matches!(op, "complete" | "interrupt") && next_state == "sleeping" {
        next_state = "awake".to_string();
    }
    if op == "complete" {
        if status != "due" {
            return Err(LoopError::invalid("An activity can be completed only after its due event"));
        }
        if !["awake", "resting", "sleeping"].contains(&next_state.as_str()) {
            return Err(LoopError::invalid("Activity state must be awake, resting, or sleeping"));
        }
        conn.execute(
            "UPDATE activities SET status='completed',ended_at=?,end_event_id=? WHERE id=?",
            params![&at_iso, event_id, activity_id],
        )?;
        let effects: Json = serde_json::from_str(&row_data).ok().and_then(|d: Json| d.get("effects").cloned()).unwrap_or(Json::Object(Map::new()));
        return Ok(json!({"state": next_state, "op": op, "activity_id": activity_id, "effects": effects}));
    }
    if op == "interrupt" {
        if !["active", "due"].contains(&status.as_str()) {
            return Err(LoopError::invalid("Only an active activity can be interrupted"));
        }
        if !["awake", "resting", "sleeping"].contains(&next_state.as_str()) {
            return Err(LoopError::invalid("Activity state must be awake, resting, or sleeping"));
        }
        if let Some(due_id) = &due_event_id {
            conn.execute("UPDATE events SET status='cancelled' WHERE id=? AND status='queued'", params![due_id])?;
        }
        conn.execute(
            "UPDATE activities SET status='interrupted',ended_at=?,end_event_id=? WHERE id=?",
            params![&at_iso, event_id, activity_id],
        )?;
        return Ok(json!({"state": next_state, "op": op, "activity_id": activity_id}));
    }
    // resume / extend
    let permitted = if op == "resume" { "interrupted" } else { "due" };
    if status != permitted {
        return Err(LoopError::invalid(format!("Activity {op} requires status {permitted}")));
    }
    if conn
        .query_row(
            "SELECT 1 FROM activities WHERE id!=? AND status IN ('active','due')",
            params![activity_id],
            |r| r.get::<_, i64>(0),
        )
        .is_ok()
    {
        return Err(LoopError::invalid("Another activity is already active; interrupt or complete it first"));
    }
    let seconds = get_i(activity, "duration_seconds");
    if !matches!(seconds, Some(n) if n >= 1) {
        return Err(LoopError::invalid(format!("Activity {op} requires positive duration_seconds")));
    }
    let state = get_s(activity, "state").unwrap_or(&row_state).to_string();
    if !["awake", "resting", "sleeping"].contains(&state.as_str()) {
        return Err(LoopError::invalid("Activity state must be awake, resting, or sleeping"));
    }
    if let Some(due_id) = &due_event_id {
        conn.execute("UPDATE events SET status='cancelled' WHERE id=? AND status='queued'", params![due_id])?;
    }
    let due_at = crate::py_isoformat(at_dt + chrono::Duration::seconds(seconds.unwrap()));
    let revision = revision + 1;
    conn.execute(
        "UPDATE activities SET status='active',state=?,due_at=?,duration_seconds=?, ended_at=NULL,end_event_id=NULL,revision=? WHERE id=?",
        params![&state, &due_at, seconds.unwrap(), revision, activity_id],
    )?;
    schedule_activity_due(conn, activity_id, &row_kind, &due_at, revision)?;
    Ok(json!({"state": state, "op": op, "activity_id": activity_id}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE activities (
                id TEXT PRIMARY KEY, kind TEXT NOT NULL, status TEXT NOT NULL, state TEXT NOT NULL,
                started_at TEXT NOT NULL, due_at TEXT NOT NULL, duration_seconds INTEGER NOT NULL,
                ended_at TEXT, start_event_id TEXT NOT NULL, due_event_id TEXT, end_event_id TEXT,
                revision INTEGER NOT NULL DEFAULT 1, data TEXT NOT NULL DEFAULT '{}'
            );
            CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn start_complete_interrupt_extend() {
        let conn = mem_db();
        let at = "2024-01-01T00:00:00+00:00";
        let res = apply_activity_decision(&conn, &json!({"op": "start", "id": "a1", "kind": "sleep", "state": "sleeping", "duration_seconds": 3600}), "e1", at).unwrap();
        assert_eq!(res["state"], json!("sleeping"));
        assert!(active_activity(&conn).unwrap().is_some());
        // second start while active fails
        assert!(apply_activity_decision(&conn, &json!({"op": "start", "id": "a2", "kind": "read", "state": "awake", "duration_seconds": 60}), "e2", at).is_err());
        // interrupt
        let res = apply_activity_decision(&conn, &json!({"op": "interrupt", "id": "a1", "state": "awake"}), "e2", at).unwrap();
        assert_eq!(res["op"], json!("interrupt"));
        assert!(active_activity(&conn).unwrap().is_none());
        // resume
        let res = apply_activity_decision(&conn, &json!({"op": "resume", "id": "a1", "duration_seconds": 120}), "e3", at).unwrap();
        assert_eq!(res["op"], json!("resume"));
        // complete requires due status
        assert!(apply_activity_decision(&conn, &json!({"op": "complete", "id": "a1"}), "e4", at).is_err());
        conn.execute("UPDATE activities SET status='due' WHERE id='a1'", []).unwrap();
        let res = apply_activity_decision(&conn, &json!({"op": "complete", "id": "a1"}), "e4", at).unwrap();
        assert_eq!(res["op"], json!("complete"));
        // sleeping complete defaults to awake
        let _ = apply_activity_decision(&conn, &json!({"op": "start", "id": "a9", "kind": "sleep", "state": "sleeping", "duration_seconds": 60}), "e9", at).unwrap();
        conn.execute("UPDATE activities SET status='due' WHERE id='a9'", []).unwrap();
        let res = apply_activity_decision(&conn, &json!({"op": "complete", "id": "a9", "state": "sleeping"}), "e10", at).unwrap();
        assert_eq!(res["state"], json!("awake"));
    }

    #[test]
    fn start_validates_data_and_effects() {
        let conn = mem_db();
        let at = "2024-01-01T00:00:00+00:00";
        assert!(apply_activity_decision(&conn, &json!({"op": "start", "id": "a1", "kind": "meal", "state": "awake", "duration_seconds": 0}), "e1", at).is_err());
        assert!(apply_activity_decision(&conn, &json!({"op": "start", "id": "a1", "kind": "meal", "state": "flying", "duration_seconds": 10}), "e1", at).is_err());
        assert!(apply_activity_decision(
            &conn,
            &json!({"op": "start", "id": "a1", "kind": "meal", "state": "awake", "duration_seconds": 10, "data": {"effects": {"food_intake": 150}},}),
            "e1", at,
        ).is_err());
        assert!(apply_activity_decision(
            &conn,
            &json!({"op": "start", "id": "a1", "kind": "meal", "state": "awake", "duration_seconds": 10, "data": {"effects": {"food_intake": 40}}}),
            "e1", at,
        ).is_ok());
        // due event was scheduled
        let due: i64 = conn.query_row("SELECT count(*) FROM events WHERE id LIKE 'activity:a1:due:%'", [], |r| r.get(0)).unwrap();
        assert_eq!(due, 1);
    }
}
