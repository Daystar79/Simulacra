//! Acceptance tests for autonomous actions (port of
//! `tests/test_autonomous_actions_acceptance.py` from the Python reference),
//! plus turn-schema, metrics, and continuity tests (items 1, 2, 4).
//!
//! Each test asserts durable state transitions (events rows, activities rows,
//! runtime config), not generated prose.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use simulacra_loop::behavior;
use simulacra_loop::cache::runtime_config;
use simulacra_loop::lifecycle::{advance, resolve, turn_schema};
use simulacra_loop::projection::pending_request;
use simulacra_loop::wake::{initialize_profile, wake_character, WakeOptions};
use simulacra_loop::{py_isoformat, Result};
use std::path::{Path, PathBuf};

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("simulacra-aa-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn body_check() -> Value {
    json!({"ate": false, "slept": false, "sensation": "none", "peaked": false})
}

fn setup_character(dir: &Path, cid: &str, card_text: &str, start: chrono::DateTime<chrono::Utc>) -> PathBuf {
    let card = dir.join(format!("{cid}.yaml"));
    std::fs::write(&card, card_text).unwrap();
    initialize_profile(dir, cid, Some(&card), None, None, 300, None, Some(&py_isoformat(start)), None).unwrap();
    dir.join(cid).join("runtime.sqlite3")
}

fn configure(db: &Path, cid: &str, interval_seconds: i64) {
    let conn = Connection::open(db).unwrap();
    let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
    behavior::configure(
        &conn,
        &mut cfg,
        &json!({"interval_seconds": interval_seconds, "capabilities": ["read", "write"], "contacts": {}}),
        chrono::Utc::now(),
    )
    .unwrap();
}

fn wake(db: &Path, event: Option<Value>, decide: &mut dyn FnMut(&Value) -> Result<Value>) -> Result<Value> {
    let mut options = WakeOptions { event, max_events: 1, ..Default::default() };
    wake_character(db, decide, &mut options)
}

fn active_activity_id(db: &Path) -> Option<String> {
    let conn = Connection::open(db).unwrap();
    conn.query_row("SELECT id FROM activities WHERE status='active'", [], |r| r.get::<_, String>(0))
        .optional()
        .unwrap()
}

fn last_decision(db: &Path) -> Value {
    let conn = Connection::open(db).unwrap();
    let raw: String = conn
        .query_row(
            "SELECT decision FROM events WHERE status='resolved' ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn decision_for(db: &Path, event_id: &str) -> Value {
    let conn = Connection::open(db).unwrap();
    let raw: String = conn
        .query_row(
            "SELECT decision FROM events WHERE id=? AND status='resolved'",
            [event_id],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}

// ===========================================================================
// Item 3: Autonomous actions acceptance tests
// ===========================================================================

#[test]
fn returning_user_does_not_auto_override_ongoing_activity() {
    let dir = tmpdir("returning");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let wake_event = json!({"id": "wake", "kind": "incoming", "text": "Morning.", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    wake(&db, Some(wake_event), &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "select", "branch": "write"},
            "activity": {"op": "start", "id": "write-verse", "kind": "writing", "state": "awake",
                         "duration_seconds": 300, "data": {"topic": "verse"}},
        }))
    })
    .unwrap();
    assert_eq!(active_activity_id(&db).as_deref(), Some("write-verse"));

    let return_event = json!({"id": "return", "kind": "incoming", "text": "Still there?", "at": py_isoformat(start + chrono::Duration::seconds(60))});
    let result = wake(&db, Some(return_event), &mut |_: &Value| {
        Ok(json!({
            "id": "return",
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Give me a minute with this.",
        }))
    })
    .unwrap();
    assert_eq!(result["events"][0]["reply"], json!("Give me a minute with this."));
    assert_eq!(active_activity_id(&db).as_deref(), Some("write-verse"));

    let return2_event = json!({"id": "return2", "kind": "incoming", "text": "Back again.", "at": py_isoformat(start + chrono::Duration::seconds(80))});
    wake(&db, Some(return2_event), &mut |_: &Value| {
        Ok(json!({
            "id": "return2",
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Soon.",
        }))
    })
    .unwrap();
    wake(&db, None, &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Soon.",
        }))
    })
    .unwrap();
    assert_eq!(active_activity_id(&db).as_deref(), Some("write-verse"));

    let due = start + chrono::Duration::seconds(450);
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        advance(&conn, &mut cfg, due, true, true, None).unwrap();
        let req = pending_request(&conn).unwrap().unwrap();
        assert_eq!(req["event"]["activity_due"], json!("write-verse"));
        resolve(
            &conn,
            &json!({
                "id": req["event"]["id"],
                "character_id": cid,
                "body_check": body_check(),
                "activity": {"op": "complete", "id": "write-verse"},
            }),
            &cfg["history"],
            due,
        )
        .unwrap();
    }
    assert_eq!(active_activity_id(&db), None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn equivalent_conditions_diverge_by_identity_and_history() {
    let dir = tmpdir("diverge");
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);

    let db_mira = setup_character(&dir, "mira", "character_id: mira\nname: Mira\n", start);
    let db_nova = setup_character(&dir, "nova", "character_id: nova\nname: Nova\ngoals:\n  sketch: {objective: Sketch the harbor}\n", start);
    configure(&db_mira, "mira", 30);
    configure(&db_nova, "nova", 30);

    let mira_event = json!({"id": "mira-timer", "kind": "incoming", "text": "...", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    wake(&db_mira, Some(mira_event), &mut |_: &Value| {
        Ok(json!({
            "id": "mira-timer",
            "character_id": "mira",
            "body_check": body_check(),
            "behavior": {"choice": "select", "branch": "write", "reason": "She wants to draft."},
        }))
    })
    .unwrap();

    let nova_event = json!({"id": "nova-timer", "kind": "incoming", "text": "...", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    wake(&db_nova, Some(nova_event), &mut |_: &Value| {
        Ok(json!({
            "id": "nova-timer",
            "character_id": "nova",
            "body_check": body_check(),
            "behavior": {"choice": "inactive", "reason": "He would rather watch the harbor."},
        }))
    })
    .unwrap();

    assert_eq!(last_decision(&db_mira)["behavior"]["branch"], json!("write"));
    assert_eq!(last_decision(&db_nova)["behavior"]["choice"], json!("inactive"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn disappointing_experience_lowers_the_stored_forecast() {
    use simulacra_memory::learning::{contextual_forecast, record_contextual_expectation};

    let mut config = json!({"history": {"activity": "awake"}, "expectations": {}});
    let dimensions = json!({"situation": "autonomous", "context": {"branch": "write"}});
    record_contextual_expectation(&mut config, "verse", &dimensions, &json!({"benefit": 80, "cost": 10}), "2026-01-01T00:00:00+00:00");
    record_contextual_expectation(&mut config, "verse", &dimensions, &json!({"benefit": 10, "cost": 80}), "2026-01-01T00:00:02+00:00");
    let forecast = contextual_forecast(&config, "verse", &dimensions).unwrap();
    assert!(forecast["benefit"].as_f64().unwrap() < 80.0);
    assert!(forecast["cost"].as_f64().unwrap() > 10.0);
    assert!((forecast["benefit"].as_f64().unwrap() - 62.5).abs() < 0.01);
    assert!((forecast["cost"].as_f64().unwrap() - 27.5).abs() < 0.01);
}

#[test]
fn activity_and_reading_progress_survive_restart() {
    let dir = tmpdir("restart");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let book_file = dir.join("verse.txt");
    std::fs::write(&book_file, (0..500).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ")).unwrap();

    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        cfg["reading"] = json!({
            "books": {"verse": {"id": "verse", "title": "Collected Verse", "path": book_file.to_string_lossy(), "chunk_words": 50}},
            "progress": {"verse": {"next_chunk": 2, "finished": false}},
            "library_root": dir.to_string_lossy(),
        });
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }

    let read_event = json!({"id": "read", "kind": "incoming", "text": "Quiet morning.", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    wake(&db, Some(read_event), &mut |_: &Value| {
        Ok(json!({
            "id": "read",
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "select", "branch": "read"},
            "activity": {"op": "start", "id": "reading", "kind": "reading", "state": "awake",
                         "duration_seconds": 120, "data": {"book": "verse"}},
        }))
    })
    .unwrap();
    assert_eq!(active_activity_id(&db).as_deref(), Some("reading"));

    {
        let conn = Connection::open(&db).unwrap();
        let cfg = runtime_config(&conn, Some(cid)).unwrap();
        let status: String = conn
            .query_row("SELECT status FROM activities WHERE id='reading'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(status, "active");
        let shelf = simulacra_loop::reading::shelf_payload(&cfg).unwrap();
        let books = shelf["books"].as_array().unwrap();
        assert_eq!(books[0]["next_chunk"], json!(2));
        assert_eq!(books[0]["finished"], json!(false));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn abandon_one_activity_for_another() {
    let dir = tmpdir("abandon");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let start_event = json!({"id": "start-work", "kind": "incoming", "text": "Morning.", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    wake(&db, Some(start_event), &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "select", "branch": "write"},
            "activity": {"op": "start", "id": "write-verse", "kind": "writing", "state": "awake",
                         "duration_seconds": 300, "data": {"topic": "verse"}},
        }))
    })
    .unwrap();
    assert_eq!(active_activity_id(&db).as_deref(), Some("write-verse"));

    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        cfg["behavior_due_at"] = json!(simulacra_loop::py_timestamp(start + chrono::Duration::seconds(80)) - 3600.0);
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }
    wake(&db, None, &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "select", "branch": "read", "reason": "The book wins."},
            "activity": {"op": "interrupt", "id": "write-verse"},
        }))
    })
    .unwrap();

    {
        let conn = Connection::open(&db).unwrap();
        let status: String = conn
            .query_row("SELECT status FROM activities WHERE id='write-verse'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(status, "interrupted");
    }
    let decision = last_decision(&db);
    assert_eq!(decision["behavior"]["branch"], json!("read"));
    assert_eq!(decision["activity"]["op"], json!("interrupt"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn choice_against_the_leading_pull_is_accepted_and_persisted() {
    let dir = tmpdir("pull");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let pull_event = json!({"id": "pull", "kind": "incoming", "text": "Morning.", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    let mut seen: Vec<Value> = Vec::new();
    let result = wake(&db, Some(pull_event), &mut |req: &Value| {
        seen.push(req.clone());
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "inactive", "reason": "She chooses the quiet anyway."},
        }))
    })
    .unwrap();
    assert_eq!(result["events"][0]["resolved"], json!(true));
    assert!(result["events"][0].get("reply").is_none());
    assert_eq!(last_decision(&db)["behavior"]["choice"], json!("inactive"));
    let packet = &seen[0];
    assert!(
        packet.get("leading_pull").is_some()
            || packet.get("psychology").is_some()
            || packet.get("behavior_context").is_some(),
        "packet carried drive/psychology context: {packet}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ===========================================================================
// Item 4: Continuity / recovery tests
// ===========================================================================

#[test]
fn recall_and_identity_survive_restart_in_the_packet_alone() {
    let dir = tmpdir("continuity");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);

    let sky_event = json!({"id": "sky", "kind": "incoming", "text": "Look at the stars.", "at": py_isoformat(start + chrono::Duration::seconds(1))});
    wake(&db, Some(sky_event), &mut |_: &Value| {
        Ok(json!({
            "id": "sky",
            "character_id": cid,
            "body_check": body_check(),
            "reply": "I memorize the pattern.",
            "remember": {"kind": "detailed", "summary": "The constellation Mira learned.",
                         "details": "Seven stars in a ladle.", "cues": ["stars"]},
        }))
    })
    .unwrap();

    let later_event = json!({"id": "later", "kind": "incoming", "text": "Do you remember the stars?", "at": py_isoformat(start + chrono::Duration::seconds(60))});
    let mut seen: Vec<Value> = Vec::new();
    wake(&db, Some(later_event), &mut |req: &Value| {
        seen.push(req.clone());
        Ok(json!({
            "id": "later",
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Yes.",
        }))
    })
    .unwrap();
    let packet = &seen[0];
    assert!(packet.get("identity_anchor").is_some(), "packet carries identity_anchor: {packet}");
    let memories = packet.get("recalled_memories").and_then(|m| m.as_array()).cloned().unwrap_or_default();
    assert!(
        memories.iter().any(|m| m.to_string().contains("constellation")),
        "packet carries cue-matched recall: {packet}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ===========================================================================
// Item 1: Turn schema tests
// ===========================================================================

#[test]
fn idle_timer_schema_forbids_speech_and_offers_pressing_needs() {
    let dir = tmpdir("schema-idle");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        cfg["history"]["hunger"] = json!(65);
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }

    let at = start + chrono::Duration::seconds(4000);
    let request = {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        advance(&conn, &mut cfg, at, true, true, None).unwrap();
        pending_request(&conn).unwrap().unwrap()
    };

    let schema = turn_schema(&request);
    assert_eq!(schema["required"], json!(["id", "body_check"]));
    assert_eq!(schema["properties"]["id"]["const"], request["event"]["id"]);
    assert!(
        schema["properties"]["presentation"]["properties"].get("says").is_none(),
        "says must be forbidden on silent timer turns: {schema}"
    );
    let any_of = schema["anyOf"].as_array().unwrap();
    let required_sets: Vec<Vec<String>> = any_of
        .iter()
        .filter_map(|b| b["required"].as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .collect();
    assert!(required_sets.iter().any(|s| s == &vec!["behavior".to_string()]), "anyOf must include behavior: {schema}");
    assert!(required_sets.iter().any(|s| s == &vec!["need_deferral".to_string()]), "anyOf must include need_deferral: {schema}");
    let deferral = &schema["properties"]["need_deferral"];
    assert_eq!(deferral["oneOf"][0]["properties"]["need"]["enum"], json!(["hunger"]));
    assert_eq!(deferral["oneOf"][0]["properties"]["reason"]["minLength"], json!(1));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn incoming_turn_schema_allows_spoken_presentation() {
    let dir = tmpdir("schema-incoming");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let event = json!({"id": "hi", "kind": "incoming", "text": "Hello.", "at": py_isoformat(start + chrono::Duration::seconds(1))});
    let mut seen: Vec<Value> = Vec::new();
    wake(&db, Some(event), &mut |req: &Value| {
        seen.push(req.clone());
        Ok(json!({
            "id": "hi",
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Hi.",
        }))
    })
    .unwrap();
    let schema = turn_schema(&seen[0]);
    assert!(schema["properties"]["presentation"]["properties"].get("says").is_some());
    let any_of = schema["anyOf"].as_array().unwrap();
    assert!(any_of.iter().any(|b| b["required"] == json!(["presentation"])), "anyOf must include presentation: {schema}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn activity_due_schema_narrows_ops_and_id() {
    let dir = tmpdir("schema-activity");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let idle_event = json!({"id": "idle-start", "kind": "incoming", "text": "...", "at": py_isoformat(start + chrono::Duration::seconds(40))});
    wake(&db, Some(idle_event), &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "select", "branch": "write"},
            "activity": {"op": "start", "id": "write-verse", "kind": "writing",
                         "state": "awake", "duration_seconds": 30,
                         "data": {"topic": "verse"}},
        }))
    })
    .unwrap();

    let due = start + chrono::Duration::seconds(4100);
    let request = {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        advance(&conn, &mut cfg, due, true, true, None).unwrap();
        pending_request(&conn).unwrap().unwrap()
    };
    assert_eq!(request["event"]["activity_due"], json!("write-verse"));
    let schema = turn_schema(&request);
    let activity = &schema["properties"]["activity"];
    assert_eq!(activity["properties"]["op"]["enum"], json!(["complete", "interrupt", "extend", "resume"]));
    assert_eq!(activity["properties"]["id"]["const"], json!("write-verse"));

    let _ = std::fs::remove_dir_all(&dir);
}

// ===========================================================================
// Item 2: Metrics tests
// ===========================================================================

#[test]
fn silence_is_counted_apart_from_failure() {
    let dir = tmpdir("metrics");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        behavior::configure(
            &conn,
            &mut cfg,
            &json!({"interval_seconds": 30, "capabilities": ["read"], "contacts": {}}),
            start,
        )
        .unwrap();
    }

    let at = start + chrono::Duration::seconds(4000);
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        advance(&conn, &mut cfg, at, true, true, None).unwrap();
    }

    wake(&db, None, &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "inactive", "reason": "Quiet is a real choice."},
        }))
    })
    .unwrap();

    let conn = Connection::open(&db).unwrap();
    let metrics = behavior::metrics(&conn).unwrap();
    assert_eq!(metrics["timer_evaluations"], json!(1));
    assert_eq!(metrics["silent_evaluations"], json!(1));
    assert_eq!(metrics["failed_evaluations"], json!(0));
    assert!(metrics["rejections_by_gate"].is_object());
    assert_eq!(metrics["opportunities_offered"], json!(0));

    let _ = std::fs::remove_dir_all(&dir);
}

// ===========================================================================
// Item 5 regression tests: EngagementPrecedenceTests (port from Python)
// ===========================================================================

#[test]
fn user_message_is_answered_before_overdue_timer_fires() {
    let dir = tmpdir("precedence");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);
    // Make the timer overdue.
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        cfg["behavior_due_at"] = json!(0.0);
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }

    let now = chrono::Utc::now();
    let m1 = json!({"id": "m1", "kind": "incoming", "text": "Morning.", "at": py_isoformat(now)});
    wake(&db, Some(m1), &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Morning!",
        }))
    })
    .unwrap();

    // Timer is overdue (due at start+30, now >> that); enqueue a second user
    // message — it must be answered before the timer fires.
    let m2 = json!({"id": "m2", "kind": "incoming", "text": "Still there?", "at": py_isoformat(chrono::Utc::now())});
    {
        let conn = Connection::open(&db).unwrap();
        let cfg = runtime_config(&conn, Some(cid)).unwrap();
        simulacra_loop::lifecycle::enqueue(&conn, &m2, &cfg["history"], chrono::Utc::now(), None).unwrap();
    }

    let mut seen: Vec<Value> = Vec::new();
    wake(&db, None, &mut |req: &Value| {
        seen.push(req.clone());
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Still here.",
        }))
    })
    .unwrap();
    assert_eq!(seen[0]["event"]["id"], json!("m2"), "user message must be answered first: {seen:?}");
    assert_ne!(seen[0]["event"].get("trigger").and_then(|t| t.as_str()), Some("behavior_timer"));

    // The overdue timer fires on a subsequent idle wake (may take a second
    // wake to drain any demoted timer event).
    let mut timer_fired = false;
    for _ in 0..3 {
        let mut options = WakeOptions { event: None, max_events: 8, ..Default::default() };
        wake_character(&db, &mut |req: &Value| {
            Ok(json!({
                "id": req["event"]["id"],
                "character_id": cid,
                "body_check": body_check(),
                "behavior": {"choice": "inactive"},
            }))
        }, &mut options)
        .unwrap();
        let conn = Connection::open(&db).unwrap();
        let raw_events: Vec<String> = {
            let mut stmt = conn.prepare("SELECT input FROM events WHERE status IN ('resolved','pending','failed') ORDER BY rowid DESC LIMIT 8").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        if raw_events.iter().any(|input| {
            serde_json::from_str::<Value>(input).map(|v| v.get("trigger").and_then(|t| t.as_str()) == Some("behavior_timer")).unwrap_or(false)
        }) {
            timer_fired = true;
            break;
        }
    }
    assert!(timer_fired, "the overdue timer must fire on an idle wake eventually");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autonomous_turn_waits_for_an_idle_wake() {
    let dir = tmpdir("idle-wake");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);
    // Make the timer overdue.
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        cfg["behavior_due_at"] = json!(0.0);
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }

    // Timer overdue; user message now; one wake with room for
    // several events must answer the user and NOT fire the timer.
    let m1 = json!({"id": "m1", "kind": "incoming", "text": "Still there?", "at": py_isoformat(chrono::Utc::now())});
    let mut options = WakeOptions { event: Some(m1), max_events: 8, ..Default::default() };
    let out = wake_character(&db, &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Here.",
        }))
    }, &mut options)
    .unwrap();
    let ids: Vec<&str> = out["events"].as_array().unwrap().iter().filter_map(|e| e["id"].as_str()).collect();
    assert_eq!(ids, vec!["m1"], "only the user message is handled, timer waits: {out}");
    assert_eq!(out["events"][0]["reply"], json!("Here."));

    // The overdue timer fires on the next (idle) wake.
    let mut seen: Vec<Value> = Vec::new();
    let mut options2 = WakeOptions { event: None, max_events: 8, ..Default::default() };
    wake_character(&db, &mut |req: &Value| {
        seen.push(req["event"].clone());
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "behavior": {"choice": "inactive"},
        }))
    }, &mut options2)
    .unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0]["id"].as_str().unwrap().starts_with("idle:"), "timer fires on idle wake: {seen:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

// ===========================================================================
// Item 7: Heartbeat lock release verification
// ===========================================================================

#[test]
fn wake_lock_is_released_after_wake_completes() {
    let dir = tmpdir("lock-release");
    let cid = "mira";
    let start = chrono::Utc::now() - chrono::Duration::minutes(5);
    let db = setup_character(&dir, cid, "character_id: mira\nname: Mira\n", start);
    configure(&db, cid, 30);

    let m1 = json!({"id": "lock-1", "kind": "incoming", "text": "Hi.", "at": py_isoformat(start + chrono::Duration::seconds(10))});
    wake(&db, Some(m1), &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Hello.",
        }))
    })
    .unwrap();

    // A second wake on the same database must succeed immediately (no stale lock).
    let m2 = json!({"id": "lock-2", "kind": "incoming", "text": "Again?", "at": py_isoformat(start + chrono::Duration::seconds(20))});
    let result = wake(&db, Some(m2), &mut |req: &Value| {
        Ok(json!({
            "id": req["event"]["id"],
            "character_id": cid,
            "body_check": body_check(),
            "reply": "Yes.",
        }))
    });
    assert!(result.is_ok(), "second wake must not be blocked by a stale lock: {:?}", result.err());

    let _ = std::fs::remove_dir_all(&dir);
}
