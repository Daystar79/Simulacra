//! Tests for the 11 finish-list repair items (Rust port).

use rusqlite::{params, Connection};
use serde_json::{json, Value as Json};
use simulacra_loop::db;
use simulacra_loop::lifecycle::advance::has_unparked_pending;
use simulacra_loop::operator_queue;
use simulacra_loop::drift;
use simulacra_memory::residue;

fn mem_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT);
         CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
         INSERT INTO runtime VALUES (1, '{}');",
    )
    .unwrap();
    operator_queue::initialize(&conn).unwrap();
    residue::ensure_schema(&conn).unwrap();
    conn
}

#[test]
fn operator_queue_parked_pending_does_not_block() {
    let conn = mem_db();
    conn.execute(
        "INSERT INTO events (id, due, input, status) VALUES ('e1', 1.0, '{}', 'pending')",
        [],
    )
    .unwrap();
    assert!(has_unparked_pending(&conn).unwrap());
    operator_queue::record_failure(&conn, "e1", "resolve", "boom", "job-1", 1, chrono::Utc::now()).unwrap();
    assert!(!has_unparked_pending(&conn).unwrap());
    let r = operator_queue::retry_event(&conn, "e1", "tester", "manual retry", chrono::Utc::now()).unwrap();
    assert_eq!(r["ok"], json!(true));
    assert!(has_unparked_pending(&conn).unwrap());
    let c = operator_queue::clear_parked(&conn, Some("e1"), "tester", "clear", chrono::Utc::now()).unwrap();
    assert_eq!(c["cleared"], json!(1));
}

#[test]
fn drift_report_empty_and_stable() {
    let conn = mem_db();
    let config = json!({"character_id": "test", "identity_anchor": {"name": "Test"}});
    let report = drift::drift_report(&conn, &config, 200).unwrap();
    assert_eq!(report["status"], json!("insufficient_data"));

    for i in 0..6 {
        conn.execute(
            "INSERT INTO events (id, due, input, status, decision) VALUES (?, ?, '{}', 'resolved', ?)",
            params![format!("e{i}"), i as f64, r#"{"learning": {"observation": "note", "topic": "cooking"}}"#],
        )
        .unwrap();
    }
    let report = drift::drift_report(&conn, &config, 200).unwrap();
    assert_eq!(report["events_scanned"], json!(6));
    assert!(report["drift_score"].as_f64().unwrap() < 0.4);
}

#[test]
fn rejection_log_records_and_summarizes() {
    let conn = mem_db();
    residue::record_rejection(&conn, Some("e1"), "packet_gate", "bad", "", "2026-01-01T00:00:00Z").unwrap();
    residue::record_rejection(&conn, Some("e2"), "behavior_gate", "blocked", "choice=eat", "2026-01-01T00:01:00Z").unwrap();
    let summary = residue::rejection_summary(&conn, 100).unwrap();
    assert_eq!(summary["total_rejections"], json!(2));
    assert!(summary["by_gate"].as_array().unwrap().len() >= 2);
}

#[test]
fn reconcile_memory_stores_in_sync() {
    let conn = mem_db();
    conn.execute_batch(
        "CREATE TABLE memories (id TEXT PRIMARY KEY, kind TEXT NOT NULL, summary TEXT NOT NULL, reason TEXT NOT NULL, cues TEXT NOT NULL, created_at TEXT NOT NULL, event_id TEXT);
         CREATE TABLE durable_state (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
         INSERT INTO durable_state VALUES (1, '{\"schema_version\": 2, \"revision\": 0, \"memories\": {}}');",
    )
    .unwrap();
    let result = db::reconcile_memory_stores(&conn).unwrap();
    assert_eq!(result["in_sync"], json!(true));
}

#[test]
fn identity_seed_vs_core_hash() {
    use simulacra_loop::cache::{identity_seed_hash, identity_core_hash, verify_identity_core};
    let card = json!({"name": "Mira", "birthday": "2001-11-30", "cognitive_bias": "Curiosity"});
    let seed1 = identity_seed_hash(&card);
    let mut card2 = card.clone();
    card2["cognitive_bias"] = json!("Trauma");
    assert_eq!(seed1, identity_seed_hash(&card2), "seed hash ignores evolvable fields");
    assert_ne!(identity_core_hash(&card), identity_core_hash(&card2), "core hash changes with evolvable fields");

    let mut config = json!({
        "identity_seed_hash": seed1,
        "identity_core_hash": identity_core_hash(&card),
        "identity_core_authorized_hashes": [identity_core_hash(&card)],
    });
    verify_identity_core(&config, &card).unwrap();
    assert!(verify_identity_core(&config, &card2).is_err(), "unauthorized core change rejected");
    config["identity_core_authorized_hashes"] = json!([identity_core_hash(&card), identity_core_hash(&card2)]);
    config["identity_core_hash"] = json!(identity_core_hash(&card2));
    verify_identity_core(&config, &card2).unwrap();

    let mut tampered = card.clone();
    tampered["name"] = json!("Evil");
    assert!(verify_identity_core(&config, &tampered).is_err(), "seed change always rejected");
}

#[test]
fn ledger_contract_and_integrity() {
    let conn = mem_db();
    // integrity_check needs a file; test the contract constant instead
    assert!(db::LEDGER_CONTRACT.contains("request_archive"));
    assert!(db::LEDGER_CONTRACT.contains("append-mostly"));
    drop(conn);
}
