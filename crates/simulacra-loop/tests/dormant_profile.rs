//! C3: looking at a dormant profile never seeds autonomy. Read paths leave
//! the runtime row byte-identical; seeding happens only via init or an
//! explicit configure/migrate; the wake gate reports no setup work.

use rusqlite::Connection;
use serde_json::{json, Value};
use simulacra_loop::cache::runtime_config;
use simulacra_loop::lifecycle::wake_status;
use simulacra_loop::wake::{check_character_wake, initialize_profile};

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("simulacra-c3-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn dormant_profile_reads_are_byte_identical_and_gate_silent() {
    let dir = tmpdir("dormant");
    let cid = "dorm";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: dorm\nname: Dorm\nage: 30\nvoice:\n  baseline: calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    // make it dormant: strip the seeded autonomy settings, as a pre-config
    // profile would look
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg: Value = {
            let data: String = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap();
            serde_json::from_str(&data).unwrap()
        };
        cfg.as_object_mut().unwrap().remove("behavior_settings");
        cfg.as_object_mut().unwrap().remove("behavior_due_at");
        // Explicitly set idle_at in the past to verify it never wakes a dormant profile
        cfg.as_object_mut().unwrap().insert("idle_at".to_string(), json!(0.0));
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }
    let raw_row = || -> String {
        let conn = Connection::open(&db).unwrap();
        conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap()
    };
    let before = raw_row();

    // read paths: runtime_config, wake-status gate, read-only preflight
    {
        let conn = Connection::open(&db).unwrap();
        let cfg = runtime_config(&conn, Some(cid)).unwrap();
        assert!(cfg.get("behavior_settings").is_none(), "read must not seed behavior_settings");
        let status = wake_status(&conn, &cfg, chrono::Utc::now()).unwrap();
        assert_ne!(status.get("reason").and_then(|r| r.as_str()), Some("schedule_setup"), "gate reports no setup work: {status}");
        assert_ne!(status.get("wake").and_then(|w| w.as_bool()), Some(true), "no ready work on a dormant profile: {status}");
    }
    let _ = check_character_wake(&db, Some(cid), false).unwrap();
    assert_eq!(raw_row(), before, "read commands leave the runtime row byte-identical");

    // explicit configure still seeds correctly
    {
        let conn = Connection::open(&db).unwrap();
        let mut cfg = runtime_config(&conn, Some(cid)).unwrap();
        simulacra_loop::behavior::configure(
            &conn,
            &mut cfg,
            &json!({"contacts": {"friend": {"channel": "dm", "min_interval_seconds": 1}}}),
            chrono::Utc::now(),
        )
        .unwrap();
    }
    let after = raw_row();
    assert_ne!(after, before, "explicit configure does write");
    let cfg: Value = serde_json::from_str(&after).unwrap();
    assert!(cfg.get("behavior_settings").is_some(), "explicit configure seeds behavior_settings");

    let _ = std::fs::remove_dir_all(&dir);
}
