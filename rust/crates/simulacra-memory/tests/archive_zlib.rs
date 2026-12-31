//! C1: memory_archive blobs are raw zlib streams at level 9, matching
//! Python's zlib.compress(summary, 9); legacy RAW1 blobs stay readable.

use rusqlite::Connection;
use simulacra_memory::recall::{compress_old_memories, zlib_compress, zlib_decompress, RECENT_MEMORY_DAYS};

#[test]
fn python_zlib_memory_fixture_decompresses_in_rust() {
    let blob = include_bytes!("fixtures/python_zlib_memory.bin");
    let expected = include_str!("fixtures/python_zlib_memory.expected.txt");
    let out = zlib_decompress(blob).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

#[test]
fn rust_zlib_round_trips_and_legacy_raw1_still_reads() {
    let data = "a long memory summary ".repeat(20).into_bytes();
    let blob = zlib_compress(&data);
    assert_eq!(&blob[..2], &[0x78, 0xda]);
    assert_eq!(zlib_decompress(&blob).unwrap(), data);
    let mut legacy = b"RAW1".to_vec();
    legacy.extend_from_slice(&data);
    assert_eq!(zlib_decompress(&legacy).unwrap(), data);
}

#[test]
fn compress_old_memories_writes_recoverable_zlib() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE recall_cards (id TEXT PRIMARY KEY, summary TEXT NOT NULL, point TEXT, recorded REAL, emotional_intensity INTEGER, physical_intensity INTEGER, remember_by_choice INTEGER);
         CREATE TABLE memories (id TEXT PRIMARY KEY, summary TEXT);",
    )
    .unwrap();
    let long = "This memory has a long tail of detail that compresses well and a short gist at the start. ".repeat(4);
    db.execute(
        "INSERT INTO recall_cards VALUES ('old1', ?, ?, 1000.0, 10, 10, 0)",
        rusqlite::params![long.clone(), long.clone()],
    )
    .unwrap();
    db.execute("INSERT INTO memories VALUES ('old1', ?)", rusqlite::params![long.clone()]).unwrap();

    let report = compress_old_memories(&db, Some("2024-06-01T00:00:00+00:00"), RECENT_MEMORY_DAYS).unwrap();
    assert_eq!(report.compressed, 1);
    let blob: Vec<u8> = db
        .query_row("SELECT compressed FROM memory_archive WHERE memory_id='old1'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(&blob[..2], &[0x78, 0xda], "archive blob is zlib");
    assert_eq!(zlib_decompress(&blob).unwrap(), long.as_bytes(), "full summary recoverable");
}
