//! Unified portable identity container: a UUID-bound, host-independent export and
//! import of all persisted state belonging to one synthetic.
//!
//! The container is a logical ownership and persistence boundary, not a single
//! physical file: it snapshots the character database's tables into one versioned,
//! checksummed JSON document. Import validates schema version and integrity, then
//! restores inside a single transaction, so an interrupted or corrupt import leaves
//! the target database unchanged. Older schema versions are rejected with a clear
//! migration error rather than silently misread.

use crate::cache::runtime_config;
use crate::db;
use crate::wake::sha256_hex;
use crate::{Json, LoopError, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;
use std::path::Path;

pub const CONTAINER_SCHEMA_VERSION: u32 = 1;

/// Tables snapshotted into the container, in dependency-safe restore order.
const CONTAINER_TABLES: &[&str] = &[
    "runtime",
    "events",
    "activities",
    "memories",
    "memory_log_queue",
    "durable_state",
    "request_archive",
    "consolidation_log",
];

fn invalid<S: Into<String>>(msg: S) -> LoopError {
    LoopError::invalid(msg)
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt
        .query_map([], |r| Ok(r.get::<_, String>(1)?))?
        .collect::<std::result::Result<Vec<String>, _>>()?;
    if cols.is_empty() {
        return Err(invalid(format!("container table missing: {table}")));
    }
    Ok(cols)
}

fn snapshot_table(conn: &Connection, table: &str) -> Result<Vec<Json>> {
    let cols = table_columns(conn, table)?;
    let col_list = cols.join(", ");
    let mut stmt = conn.prepare(&format!("SELECT {col_list} FROM {table}"))?;
    let n = cols.len();
    let rows = stmt
        .query_map([], |r| {
            let mut row = serde_json::Map::new();
            for (i, col) in cols.iter().enumerate() {
                let value: rusqlite::types::Value = r.get(i)?;
                row.insert(col.clone(), value_to_json(value));
            }
            Ok(Json::Object(row))
        })?
        .collect::<std::result::Result<Vec<Json>, _>>()?;
    let _ = n;
    Ok(rows)
}

fn value_to_json(value: rusqlite::types::Value) -> Json {
    use rusqlite::types::Value;
    match value {
        Value::Null => Json::Null,
        Value::Integer(i) => json!(i),
        Value::Real(f) => json!(f),
        Value::Text(t) => json!(t),
        Value::Blob(b) => json!(b),
    }
}

/// Export the full persisted state of the character bound to `db` as a versioned,
/// checksummed container document.
pub fn export_container(db_path: &Path) -> Result<Json> {
    let conn = db::runtime_connection(db_path)?;
    let config = runtime_config(&conn, None)?;
    let character_id = config
        .get("character_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid("runtime config has no character_id"))?
        .to_string();
    let mut data = serde_json::Map::new();
    for table in CONTAINER_TABLES {
        if !db::table_exists(&conn, table)? {
            continue;
        }
        data.insert(table.to_string(), json!(snapshot_table(&conn, table)?));
    }
    let data = Json::Object(data);
    let payload = serde_json::to_string(&data)?;
    let checksum = sha256_hex(payload.as_bytes());
    Ok(json!({
        "schema_version": CONTAINER_SCHEMA_VERSION,
        "container_kind": "simulacra.identity_container",
        "character_id": character_id,
        "exported_at": crate::py_isoformat(crate::now_utc()),
        "checksum": checksum,
        "data": data,
    }))
}

/// Validate and atomically restore a container into `db_path`.
/// Any validation failure or mid-import error leaves the target database unchanged.
pub fn import_container(db_path: &Path, container: &Json) -> Result<Json> {
    let version = container
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| invalid("container missing schema_version"))?;
    if version > CONTAINER_SCHEMA_VERSION as u64 {
        return Err(invalid(format!(
            "container schema_version {version} is newer than supported {}; upgrade the host before import",
            CONTAINER_SCHEMA_VERSION
        )));
    }
    // Backward-compatible migration hook: version 1 is the only defined version;
    // older/newer versions fail closed rather than misread.
    if version != CONTAINER_SCHEMA_VERSION as u64 {
        return Err(invalid(format!(
            "no migration path from container schema_version {version}"
        )));
    }
    let character_id = container
        .get("character_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid("container missing character_id"))?
        .to_string();
    let data = container
        .get("data")
        .ok_or_else(|| invalid("container missing data"))?;
    let payload = serde_json::to_string(data)?;
    let expected = container
        .get("checksum")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid("container missing checksum"))?;
    if sha256_hex(payload.as_bytes()) != expected {
        return Err(invalid("container checksum mismatch; refusing import"));
    }

    let conn = db::runtime_connection(db_path)?;
    let summary = db::staged_transaction(&conn, |c| -> Result<Json> {
        for table in CONTAINER_TABLES {
            let Some(rows) = data.get(*table).and_then(|v| v.as_array()) else { continue };
            if !db::table_exists(c, table)? {
                return Err(invalid(format!("target database missing table {table}")));
            }
            c.execute(&format!("DELETE FROM {table}"), [])?;
            let cols = table_columns(c, table)?;
            let placeholders = cols.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            for row in rows {
                let mut values: Vec<rusqlite::types::Value> = Vec::with_capacity(cols.len());
                for col in &cols {
                    values.push(json_to_value(row.get(col).cloned().unwrap_or(Json::Null)));
                }
                c.execute(
                    &format!("INSERT INTO {table} ({}) VALUES ({placeholders})", cols.join(", ")),
                    rusqlite::params_from_iter(values.iter()),
                )?;
            }
        }
        Ok(json!({"imported": true, "character_id": character_id, "schema_version": version}))
    })?;
    Ok(summary)
}

fn json_to_value(v: Json) -> rusqlite::types::Value {
    use rusqlite::types::Value;
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Integer(if b { 1 } else { 0 }),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Integer(i)
            } else {
                Value::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(s) => Value::Text(s),
        Json::Array(a) => Value::Text(serde_json::to_string(&a).unwrap_or_default()),
        Json::Object(o) => Value::Text(serde_json::to_string(&o).unwrap_or_default()),
    }
}

/// Convenience: export to a JSON file path.
pub fn export_container_file(db_path: &Path, out: &Path) -> Result<Json> {
    let container = export_container(db_path)?;
    std::fs::write(out, serde_json::to_string_pretty(&container)?)?;
    Ok(container)
}

/// Convenience: import from a JSON file path.
pub fn import_container_file(db_path: &Path, container_path: &Path) -> Result<Json> {
    let text = std::fs::read_to_string(container_path)?;
    let container: Json = serde_json::from_str(&text)?;
    import_container(db_path, &container)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::transaction;

    fn seed_db(path: &Path) {
        transaction(path, false, |c| {
            c.execute_batch(
                "CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
                 CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT);
                 CREATE TABLE durable_state (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
                 CREATE TABLE memories (id TEXT PRIMARY KEY, entry TEXT NOT NULL);
                 CREATE TABLE memory_log_queue (id TEXT PRIMARY KEY NOT NULL, entry TEXT NOT NULL);
                 CREATE TABLE request_archive (event_id TEXT PRIMARY KEY, compressed BLOB NOT NULL);
                 CREATE TABLE activities (id TEXT PRIMARY KEY, status TEXT NOT NULL, due_at REAL);
                 CREATE TABLE consolidation_log (day TEXT PRIMARY KEY NOT NULL, completed_at REAL NOT NULL, event_count INTEGER NOT NULL);",
            )?;
            c.execute(
                "INSERT INTO runtime (id, data) VALUES (1, ?)",
                params![r#"{"character_id": "ava", "name": "Ava"}"#],
            )?;
            c.execute(
                "INSERT INTO events (id, due, input, status, request, decision) VALUES ('e1', 100.0, '{}', 'resolved', NULL, '{\"reply\":\"hi\"}')",
                [],
            )?;
            c.execute("INSERT INTO durable_state (id, data) VALUES (1, ?)", params![r#"{"schema_version": 2, "revision": 0, "memories": {}}"#])?;
            c.execute("INSERT INTO memories (id, entry) VALUES ('m1', '{}')", [])?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn export_import_round_trip_preserves_state() {
        let dir = std::env::temp_dir().join(format!("container_rt_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.db");
        let dst = dir.join("dst.db");
        seed_db(&src);
        seed_db(&dst);

        let container = export_container(&src).unwrap();
        assert_eq!(container["schema_version"], json!(1));
        assert_eq!(container["character_id"], json!("ava"));

        let summary = import_container(&dst, &container).unwrap();
        assert_eq!(summary["imported"], json!(true));

        let src_conn = db::runtime_connection(&src).unwrap();
        let dst_conn = db::runtime_connection(&dst).unwrap();
        for table in CONTAINER_TABLES {
            let a = snapshot_table(&src_conn, table).unwrap();
            let b = snapshot_table(&dst_conn, table).unwrap();
            assert_eq!(a, b, "table {table} differs after import");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_or_foreign_container_is_rejected_atomically() {
        let dir = std::env::temp_dir().join(format!("container_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.db");
        let dst = dir.join("dst.db");
        seed_db(&src);
        seed_db(&dst);
        let mut container = export_container(&src).unwrap();
        // Tamper with data after checksum was computed.
        container["data"]["events"][0]["status"] = json!("tampered");
        let before = export_container(&dst).unwrap();
        assert!(import_container(&dst, &container).is_err());
        // Target unchanged.
        let after = export_container(&dst).unwrap();
        assert_eq!(before["data"], after["data"]);
        // Newer schema version fails closed.
        let mut future = export_container(&src).unwrap();
        future["schema_version"] = json!(99);
        assert!(import_container(&dst, &future).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
