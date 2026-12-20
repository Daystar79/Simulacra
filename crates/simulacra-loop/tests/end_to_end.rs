//! A6: one end-to-end integration test driving a synthetic profile through
//! the whole loop with a scripted decide callback — no model, no network.
//!
//! Covers, in one lived sequence: init at 300s idle; an incoming turn answered
//! with a multi-paragraph `presentation`; a hard rejection that leaves the
//! event pending with the clock unmoved, followed by a valid retry; an
//! idle/behavior turn; an autonomous contact claimed exactly once under
//! repeated claim attempts, delivered, and answered; a reading passage
//! that advances only on resolve; and sleep/wake. Scene time is controlled
//! through the database, not wall-clock sleeps.

use rusqlite::Connection;
use serde_json::{json, Value};
use simulacra_loop::behavior;
use simulacra_loop::cache::runtime_config;
use simulacra_loop::reading;
use simulacra_loop::wake::{initialize_profile, wake_character, WakeOptions};
use simulacra_loop::{LoopError, Result};
use std::path::{Path, PathBuf};

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("simulacra-a6-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn db_path(dir: &Path, cid: &str) -> PathBuf {
    dir.join(cid).join("runtime.sqlite3")
}

fn config_of(db: &Path) -> Value {
    let conn = Connection::open(db).unwrap();
    let data: String = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap();
    serde_json::from_str(&data).unwrap()
}

fn set_config(db: &Path, f: impl FnOnce(&mut Value)) {
    let conn = Connection::open(db).unwrap();
    let mut cfg = runtime_config(&conn, None).unwrap();
    f(&mut cfg);
    conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
}

fn event_status(db: &Path, event_id: &str) -> String {
    let conn = Connection::open(db).unwrap();
    conn.query_row("SELECT status FROM events WHERE id=?", [event_id], |r| r.get::<_, String>(0)).unwrap()
}

fn pending_deliveries(db: &Path) -> Vec<String> {
    let conn = Connection::open(db).unwrap();
    let mut rows = conn.prepare("SELECT id FROM behavior_delivery WHERE status='pending'").unwrap();
    rows.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()).collect()
}

fn body_check(ate: bool, slept: bool, sensation: &str) -> Value {
    json!({"ate": ate, "slept": slept, "sensation": sensation})
}

fn wake(db: &Path, event: Option<Value>, decide: &mut dyn FnMut(&Value) -> Result<Value>) -> Result<Value> {
    let mut options = WakeOptions { event, max_events: 8, ..Default::default() };
    wake_character(db, decide, &mut options)
}

#[test]
fn lived_sequence_end_to_end() {
    let dir = tmpdir("lived");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(
        &card,
        "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n",
    )
    .unwrap();
    let book = dir.join("book.txt");
    std::fs::write(&book, (0..500).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ")).unwrap();

    // --- Init at the 300s house default -------------------------------------
    let init = initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    assert_eq!(init["initialized"], true);
    let db = db_path(&dir, cid);
    let cfg = config_of(&db);
    assert_eq!(cfg["idle_seconds"], json!(300), "house default idle is 300s");

    // Configure behavior contacts and a reading shelf on the synthetic runtime.
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, None).unwrap();
        let now = chrono::Utc::now();
        behavior::configure(
            &conn,
            &mut cfg,
            &json!({"contacts": {"friend": {"channel": "dm", "min_interval_seconds": 1}}}),
            now,
        )
        .unwrap();
        reading::configure(
            &conn,
            &mut cfg,
            &json!({"books": [{"id": "b1", "title": "Test Book", "path": book.to_string_lossy(), "chunk_words": 100}]}),
            now,
        )
        .unwrap();
    }

    // --- Incoming turn answered with multi-paragraph presentation ------------
    let evt1 = json!({"id": "evt-1", "kind": "incoming", "character_id": cid,
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "stimulus": {"text": "Hello there.\n\nHow are you?"}});
    let result = wake(&db, Some(evt1.clone()), &mut |req| {
        assert_eq!(req["event"]["id"], "evt-1");
        Ok(json!({
            "id": "evt-1", "character_id": cid,
            "presentation": {"says": "First paragraph.\n\nSecond paragraph."},
            "body_check": body_check(false, false, "none"),
        }))
    })
    .unwrap();
    let turn = &result["events"][0];
    assert_eq!(turn["resolved"], true, "evt-1 should resolve: {turn}");
    let reply = turn["reply"].as_str().unwrap();
    assert!(reply.contains("First paragraph.") && reply.contains("Second paragraph."), "reply keeps both paragraphs: {reply:?}");
    assert!(reply.contains("\n\n"), "multi-paragraph speech keeps its paragraph break: {reply:?}");

    // --- Hard rejection: event stays pending, clock unmoved ------------------
    // The rejected event carries the current scene time, so any clock movement
    // caused by the rejection itself would show up as a changed last_event_at.
    let clock_before = config_of(&db)["history"]["last_event_at"].clone();
    let evt2_at = clock_before.as_str().unwrap().to_string();
    let evt2 = json!({"id": "evt-2", "kind": "incoming", "character_id": cid,
        "at": evt2_at,
        "stimulus": {"text": "Are you there?"}});
    let rejected = wake(&db, Some(evt2.clone()), &mut |_req| Err(LoopError::invalid("hard rejection")));
    assert!(rejected.is_err(), "a rejected decision surfaces as an error");
    assert!(
        matches!(event_status(&db, "evt-2").as_str(), "queued" | "pending"),
        "rejected event stays pending: {}",
        event_status(&db, "evt-2")
    );
    assert_eq!(
        config_of(&db)["history"]["last_event_at"], clock_before,
        "a rejection must not move the clock"
    );

    // Valid retry of the same event resolves it.
    let retried = wake(&db, Some(evt2), &mut |req| {
        Ok(json!({"id": req["event"]["id"], "character_id": cid, "reply": "Yes, here.", "body_check": body_check(false, false, "none")}))
    })
    .unwrap();
    assert_eq!(retried["events"][0]["resolved"], true, "retry resolves: {retried}");
    assert_eq!(event_status(&db, "evt-2"), "resolved");
    assert_eq!(
        config_of(&db)["history"]["last_event_at"], json!(evt2_at),
        "the valid retry advances the clock to the event time"
    );

    // --- Idle/behavior turn: autonomous contact ------------------------------
    // Scene time control: move the idle and behavior deadlines into the past.
    set_config(&db, |cfg| {
        cfg["idle_at"] = json!(0.0);
        cfg["behavior_due_at"] = json!(0.0);
    });
    let behavior_result = wake(&db, None, &mut |req| {
        assert_eq!(req["event"]["trigger"], "behavior_timer", "idle turn becomes a behavior timer: {req}");
        assert!(req.get("behavior_context").is_some(), "behavior turns carry a behavior context");
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid,
            "body_check": body_check(false, false, "none"),
            "behavior": {"choice": "select", "branch": "contact", "recipient": "friend", "message": "Ping from Ava."},
        }))
    })
    .unwrap();
    let bturn = &behavior_result["events"][0];
    assert_eq!(bturn["behavior_status"], "pending", "contact queues a pending delivery: {bturn}");
    assert_eq!(pending_deliveries(&db).len(), 1);

    // Concurrent claim attempts yield exactly one delivery.
    {
        let conn = Connection::open(&db).unwrap();
        let cfg = runtime_config(&conn, None).unwrap();
        let now = chrono::Utc::now();
        let first = behavior::claim(&conn, &cfg, now).unwrap().expect("first claim returns the delivery");
        assert_eq!(first["message"], "Ping from Ava.");
        let second = behavior::claim(&conn, &cfg, now).unwrap();
        assert!(second.is_none(), "a second concurrent claim finds nothing pending: {second:?}");
        let ack = behavior::acknowledge(&conn, &json!({"id": first["id"], "status": "sent"}), now).unwrap();
        assert_eq!(ack["status"], "sent");
    }
    assert_eq!(pending_deliveries(&db).len(), 0, "claimed delivery is no longer pending");

    // The contact is answered with an ordinary incoming turn; no pending
    // contact message may appear in its resolve result.
    let evt3 = json!({"id": "evt-3", "kind": "incoming", "character_id": cid,
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "relationship_target": "friend", "stimulus": {"text": "Pong!"}});
    let answered = wake(&db, Some(evt3), &mut |req| {
        Ok(json!({"id": req["event"]["id"], "character_id": cid, "reply": "Glad you pinged.", "body_check": body_check(false, false, "none")}))
    })
    .unwrap();
    let aturn = &answered["events"][0];
    assert_eq!(aturn["resolved"], true);
    assert!(aturn.get("message").is_none(), "no contact message leaks into a resolve result: {aturn}");
    assert!(aturn.get("behavior_resolution").is_none() || aturn["behavior_resolution"]["status"] != "pending");
    assert_eq!(pending_deliveries(&db).len(), 0);

    // --- Reading passage advances only on resolve ----------------------------
    let evt4 = json!({"id": "evt-4", "kind": "incoming", "character_id": cid,
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "stimulus": {"text": "I want to read."}});
    wake(&db, Some(evt4), &mut |req| {
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid, "reply": "Settling in with a book.",
            "body_check": body_check(false, false, "none"),
            "activity": {"op": "start", "id": "r1", "kind": "reading", "state": "resting", "duration_seconds": 3600,
                          "data": {"book": "Test Book"}},
        }))
    })
    .unwrap();
    // The activity-starting turn carried no passage yet, so nothing advanced.
    assert!(config_of(&db).pointer("/reading/progress/b1").is_none(), "bookmark unmoved by the starting turn");

    let evt5 = json!({"id": "evt-5", "kind": "incoming", "character_id": cid,
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "stimulus": {"text": "Still reading."}});
    let mut mid_flight_progress: Option<Value> = None;
    let read_result = wake(&db, Some(evt5), &mut |req| {
        // Decide runs after prepare (projection) but before resolve: the
        // passage is already attached to the request, yet the bookmark must
        // not have moved.
        assert!(req.get("reading").is_some(), "reading turn carries its passage: {req}");
        mid_flight_progress = config_of(&db).pointer("/reading/progress/b1").cloned();
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid, "reply": "One more page.",
            "body_check": body_check(false, false, "none"),
            "activity": {"op": "interrupt", "id": "r1", "state": "awake"},
        }))
    })
    .unwrap();
    assert_eq!(read_result["events"][0]["resolved"], true);
    let progress_before = mid_flight_progress.unwrap_or(Value::Null);
    let progress_after = config_of(&db).pointer("/reading/progress/b1").cloned().unwrap();
    assert_eq!(progress_before.pointer("/next_chunk"), None, "prepare must not move the bookmark: {progress_before}");
    assert_eq!(progress_after["next_chunk"], json!(1), "resolve advances the bookmark exactly one chunk: {progress_after}");

    // --- Sleep and waking ------------------------------------------------------
    let evt6 = json!({"id": "evt-6", "kind": "incoming", "character_id": cid,
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "stimulus": {"text": "Time to sleep."}});
    wake(&db, Some(evt6), &mut |req| {
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid,
            "body_check": body_check(false, true, "none"),
            "activity": {"op": "start", "id": "s1", "kind": "sleep", "state": "sleeping", "duration_seconds": 3600},
        }))
    })
    .unwrap();
    assert_eq!(config_of(&db).pointer("/history/activity").cloned(), Some(json!("sleeping")), "character is asleep");

    let evt7 = json!({"id": "evt-7", "kind": "incoming", "character_id": cid,
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "stimulus": {"text": "Morning."}});
    let woke = wake(&db, Some(evt7), &mut |req| {
        Ok(json!({
            "id": req["event"]["id"], "character_id": cid, "reply": "Morning.",
            "body_check": body_check(false, false, "none"),
            "activity": {"op": "interrupt", "id": "s1", "state": "sleeping"},
        }))
    })
    .unwrap();
    assert_eq!(woke["events"][0]["resolved"], true);
    assert_eq!(config_of(&db).pointer("/history/activity").cloned(), Some(json!("awake")), "character woke up");

    let _ = std::fs::remove_dir_all(&dir);
}
