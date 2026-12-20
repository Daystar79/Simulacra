//! C5: verbatim log import and Python-precision timestamps.
//!
//! - A character log with comments, odd formatting, and tricky YAML scalars
//!   imports byte-identical (provision parses for validation, writes the
//!   original text back — it does not re-emit through serde_yaml).
//! - `py_isoformat` matches Python's `datetime.isoformat()` for aware UTC
//!   datetimes: `+00:00` offset (not `Z`), microseconds only when nonzero.

use serde_json::json;
use simulacra_loop::wake::initialize_profile;
use simulacra_loop::py_isoformat;
use std::path::PathBuf;

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("simulacra-c5-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn log_imports_byte_identical() {
    let dir = tmpdir("verbatim");
    let cid = "mira";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: mira\nname: Mira\nage: 29\nvoice:\n  baseline: Warm.\n  conversational_stance: easy\n").unwrap();

    // Comments, blank lines, YAML 1.1 booleans, hex, quoted strings, a
    // multiline scalar, and a value that does not survive a JSON round-trip.
    let log_text = "# Mira's log — kept verbatim\ncharacter_id: mira\n\nname: Mira\nlikes_yes: yes\ncode: 0x1F\nquoted: \"true\"\ntilde: ~\nmultiline: |\n  line one\n  line two\nnotes:\n  - first\n  - second   # trailing comment\n";
    let log = dir.join("character_log.yaml");
    std::fs::write(&log, log_text).unwrap();

    let init = initialize_profile(&dir, cid, Some(&card), Some(&log), None, 300, None, None, None).unwrap();
    assert_eq!(init["initialized"], json!(true));

    let imported = std::fs::read_to_string(dir.join(cid).join("character_log.yaml")).unwrap();
    assert_eq!(imported, log_text, "imported log must be byte-identical to the source");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn log_without_character_id_is_the_only_rewrite() {
    let dir = tmpdir("rewrite");
    let cid = "noa";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: noa\nname: Noa\nage: 31\nvoice:\n  baseline: Bright.\n  conversational_stance: easy\n").unwrap();
    // No character_id in the log: Python re-dumps only in this case.
    let log_text = "name: Noa\nmood: calm\n";
    let log = dir.join("character_log.yaml");
    std::fs::write(&log, log_text).unwrap();

    initialize_profile(&dir, cid, Some(&card), Some(&log), None, 300, None, None, None).unwrap();
    let imported = std::fs::read_to_string(dir.join(cid).join("character_log.yaml")).unwrap();
    let parsed: serde_yaml::Value = serde_yaml::from_str(&imported).unwrap();
    assert_eq!(parsed["character_id"], serde_yaml::Value::String(cid.to_string()));
    assert_eq!(parsed["mood"], serde_yaml::Value::String("calm".to_string()));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn py_isoformat_matches_python() {
    use chrono::{TimeZone, Utc};
    // No microseconds -> no fractional part, +00:00 offset (not Z).
    let whole = Utc.with_ymd_and_hms(2026, 12, 20, 11, 7, 1).unwrap();
    assert_eq!(py_isoformat(whole), "2026-12-20T11:07:01+00:00");
    // Microseconds -> six digits, still +00:00.
    let micro = Utc.with_ymd_and_hms(2026, 12, 20, 11, 7, 1).unwrap() + chrono::Duration::microseconds(123456);
    assert_eq!(py_isoformat(micro), "2026-12-20T11:07:01.123456+00:00");
    // Round-trips through Python's fromisoformat semantics (chrono parse).
    let back = chrono::DateTime::parse_from_rfc3339(&py_isoformat(micro)).unwrap();
    assert_eq!(back.with_timezone(&Utc), micro);
}
