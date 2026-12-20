//! C1: request_archive blobs are raw zlib streams at level 9, readable by
//! Python's zlib.decompress and by legacy RAW1 readers.

use rusqlite::Connection;
use serde_json::{json, Value};
use simulacra_loop::db::{compact_event_requests, zlib_compress, zlib_decompress};
use simulacra_loop::wake::initialize_profile;

#[test]
fn python_zlib_fixture_decompresses_in_rust() {
    let blob = include_bytes!("fixtures/python_zlib_request.bin");
    let expected = include_str!("fixtures/python_zlib_request.expected.json");
    let out = zlib_decompress(blob).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), expected, "Python zlib blob must decompress to the original request JSON");
}

#[test]
fn rust_zlib_round_trips_and_legacy_raw1_still_reads() {
    let data = b"{\"id\": \"evt-x\", \"status\": \"resolved\"}";
    let blob = zlib_compress(data);
    // raw zlib stream: starts with the zlib header, no RAW1 prefix
    assert_eq!(&blob[..2], &[0x78, 0xda], "zlib level-9 magic");
    assert_eq!(zlib_decompress(&blob).unwrap(), data);
    // legacy RAW1-framed plain bytes remain readable
    let mut legacy = b"RAW1".to_vec();
    legacy.extend_from_slice(data);
    assert_eq!(zlib_decompress(&legacy).unwrap(), data);
}

#[test]
fn auto_compaction_leaves_a_recoverable_zlib_archive() {
    let dir = std::env::temp_dir().join(format!("simulacra-c1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: c1\nname: C1\nage: 30\nvoice:\n  baseline: calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, "c1", Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join("c1").join("runtime.sqlite3");
    let conn = Connection::open(&db).unwrap();

    // a resolved event with a full request, Python-shaped
    let request = json!({
        "event": {"id": "evt-arch", "kind": "incoming"},
        "tick": {"psychosomatic_snapshot": {"autonomic_state": {"activity": "awake"}}},
        "at": "2026-12-20T10:00:00Z",
        "status": "resolved",
    });
    conn.execute(
        "INSERT INTO events (id, due, input, status, request) VALUES ('evt-arch', 0, ?, 'resolved', ?)",
        rusqlite::params![request.to_string(), request.to_string()],
    )
    .unwrap();

    let report = compact_event_requests(&conn, true).unwrap();
    assert_eq!(report["archived"], true);
    assert_eq!(report["eligible"], json!(1));

    let blob: Vec<u8> = conn
        .query_row("SELECT compressed FROM request_archive WHERE event_id='evt-arch'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(&blob[..2], &[0x78, 0xda], "archived blob is a zlib stream");
    let recovered = zlib_decompress(&blob).unwrap();
    let recovered: Value = serde_json::from_slice(&recovered).unwrap();
    assert_eq!(recovered, request, "archive round-trips the full request losslessly");
    // the live row keeps only the slim evidence keys
    let slim: String = conn.query_row("SELECT request FROM events WHERE id='evt-arch'", [], |r| r.get(0)).unwrap();
    let slim: Value = serde_json::from_str(&slim).unwrap();
    assert!(slim.get("tick").is_none(), "slimmed: {slim}");

    let _ = std::fs::remove_dir_all(&dir);
}
