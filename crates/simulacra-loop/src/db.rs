//! SQLite file locking, schema helpers, path checks, and archive compaction
//! (port of `golem_loop_modules/db.py`). All DB access goes through rusqlite.

use crate::behavior;
use crate::host_notes;
use simulacra_memory::{recall, residue};
use crate::{get_s, Json, LoopError, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

lazy_static::lazy_static! {
    /// db file -> mtime stamp when the activity schema was last ensured.
    static ref SCHEMA_ENSURED: Mutex<std::collections::HashMap<String, u64>> = Mutex::new(std::collections::HashMap::new());
}

// ---------------------------------------------------------------------------
// Locking and connections
// ---------------------------------------------------------------------------

/// Exclusive advisory lock on a lock file, held until dropped (C2).
///
/// This is the *same* OS-level `flock(LOCK_EX)` Python takes in
/// `golem_loop_modules/db.py::file_lock` on the same `{db}.wake.lock` path,
/// so a Python-held lock blocks Rust and vice versa. A killed holder releases
/// immediately — there is no stale-reclaim window. The lock file itself is
/// left in place, as Python does; only the advisory lock is dropped.
pub struct FileLock {
    file: std::fs::File,
    #[allow(dead_code)]
    path: PathBuf,
}

impl FileLock {
    pub fn acquire(lock_path: &Path) -> Result<FileLock> {
        if let Some(parent) = lock_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        use std::os::unix::io::AsRawFd;
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).open(lock_path)?;
        // Blocking exclusive advisory lock — identical to Python's
        // fcntl.flock(lock, fcntl.LOCK_EX). The OS releases it on process death.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(FileLock { file, path: lock_path.to_path_buf() })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// Open a runtime connection with the WAL pragmas the Python loop sets.
pub fn runtime_connection(db: &Path) -> Result<Connection> {
    let conn = Connection::open(db)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;")?;
    Ok(conn)
}

/// One committed transaction on an already-open runtime connection.
pub fn staged_transaction<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match f(conn) {
        Ok(value) => {
            conn.execute_batch("COMMIT")?;
            Ok(value)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Open a connection, run one staged transaction, then flush the memory log.
pub fn transaction<T>(
    db: &Path, mirror: bool, f: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    let conn = runtime_connection(db)?;
    let value = staged_transaction(&conn, f)?;
    if mirror {
        flush_memory_log(&conn)?;
    }
    Ok(value)
}

/// Publish only committed memories into the database durable state.
pub fn flush_memory_log(conn: &Connection) -> Result<()> {
    let pending = conn
        .query_row("SELECT 1 FROM memory_log_queue LIMIT 1", [], |r| r.get::<_, i64>(0))
        .optional()?;
    if pending.is_some() {
        staged_transaction(conn, |conn| {
            let entries = pending_log_entries(conn)?;
            if !entries.is_empty() {
                let config = crate::cache::runtime_config(conn, None)?;
                if config.get("lifecycle").and_then(|v| v.as_str()) != Some("deleting")
                    && config.get("lifecycle").and_then(|v| v.as_str()) != Some("deleted")
                {
                    mirror_memories_durable(conn, &entries, config.get("character_id").and_then(|v| v.as_str()))?;
                }
                conn.execute("DELETE FROM memory_log_queue", [])?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------

// Match resolve_relationship_target for both current and legacy event payloads.
const SQL_WHITESPACE: &str = "char(9,10,11,12,13,28,29,30,31,32,133,160,5760,8192,8193,8194,8195,8196,8197,8198,8199,8200,8201,8202,8232,8233,8239,8287,12288)";

fn event_speaker_sql() -> String {
    format!(
        "coalesce(
            CASE json_type(input, '$.relationship_target') WHEN 'text'
                 THEN nullif(trim(json_extract(input, '$.relationship_target'), {SQL_WHITESPACE}), '') END,
            CASE json_type(input, '$.stimulus.caller_or_target') WHEN 'text'
                 THEN nullif(nullif(trim(json_extract(input, '$.stimulus.caller_or_target'), {SQL_WHITESPACE}), ''), 'caller') END
        )"
    )
}

const RESOLVED_INCOMING: &str = "status='resolved' AND json_extract(input,'$.kind')='incoming'";

pub fn ensure_contact_indexes(conn: &Connection) -> Result<()> {
    conn.execute(
        &format!("CREATE INDEX IF NOT EXISTS incoming_due ON events(due) WHERE {RESOLVED_INCOMING}"),
        [],
    )?;
    conn.execute(
        &format!(
            "CREATE INDEX IF NOT EXISTS incoming_speaker_due ON events(({}) ,due) WHERE {RESOLVED_INCOMING}",
            event_speaker_sql()
        ),
        [],
    )?;
    Ok(())
}

/// Non-destructive migration for persistent runtimes created before activities.
pub fn ensure_activity_schema(conn: &Connection) -> Result<()> {
    let db_file: Option<String> = conn
        .query_row("PRAGMA database_list", [], |r| r.get::<_, String>(2))
        .ok();
    let stamp = db_file.as_ref().and_then(|f| std::fs::metadata(f).ok()).and_then(|m| m.modified().ok()).map(|t| {
        t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)
    });
    if let (Some(file), Some(stamp)) = (&db_file, stamp) {
        if SCHEMA_ENSURED.lock().unwrap().get(file) == Some(&stamp) {
            return Ok(());
        }
    }
    conn.execute(
        "CREATE TABLE IF NOT EXISTS activities (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            status TEXT NOT NULL,
            state TEXT NOT NULL,
            started_at TEXT NOT NULL,
            due_at TEXT NOT NULL,
            duration_seconds INTEGER NOT NULL,
            ended_at TEXT,
            start_event_id TEXT NOT NULL,
            due_event_id TEXT,
            end_event_id TEXT,
            revision INTEGER NOT NULL DEFAULT 1,
            data TEXT NOT NULL DEFAULT '{}'
        )",
        [],
    )?;
    let columns: HashSet<String> = conn
        .prepare("PRAGMA table_info(activities)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    if !columns.contains("duration_seconds") {
        conn.execute("ALTER TABLE activities ADD COLUMN duration_seconds INTEGER NOT NULL DEFAULT 0", [])?;
    }
    conn.execute("CREATE INDEX IF NOT EXISTS activity_status_due ON activities(status, due_at)", [])?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS memories (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            summary TEXT NOT NULL,
            reason TEXT NOT NULL,
            cues TEXT NOT NULL,
            created_at TEXT NOT NULL,
            event_id TEXT
        )",
        [],
    )?;
    conn.execute("CREATE TABLE IF NOT EXISTS memory_log_queue (id TEXT PRIMARY KEY NOT NULL, entry TEXT NOT NULL)", [])?;
    recall::ensure_schema(conn)?;
    host_notes::initialize(conn)?;
    behavior::ensure_schema(conn)?;
    ensure_durable_schema(conn)?;
    residue::ensure_schema(conn)?;
    crate::operator_queue::initialize(conn)?;
    if conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name='events' AND type='table'", [], |r| r.get::<_, i64>(0))
        .is_ok()
    {
        ensure_contact_indexes(conn)?;
    }
    if let (Some(file), Some(stamp)) = (db_file, stamp) {
        SCHEMA_ENSURED.lock().unwrap().insert(file, stamp);
    }
    Ok(())
}

/// The durable character state lives in the database, not a YAML log.
pub fn ensure_durable_schema(conn: &Connection) -> Result<()> {
    conn.execute("CREATE TABLE IF NOT EXISTS durable_state (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)", [])?;
    Ok(())
}

/// The durable character state row, or None when never initialized.
pub fn load_durable(conn: &Connection) -> Result<Option<Json>> {
    if !table_exists(conn, "durable_state")? {
        return Ok(None);
    }
    match conn.query_row("SELECT data FROM durable_state WHERE id=1", [], |r| r.get::<_, String>(0)).optional()? {
        Some(data) => Ok(Some(serde_json::from_str(&data)?)),
        None => Ok(None),
    }
}

pub fn save_durable(conn: &Connection, durable: &Json) -> Result<()> {
    ensure_durable_schema(conn)?;
    conn.execute(
        "INSERT INTO durable_state (id, data) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
        params![serde_json::to_string(durable)?],
    )?;
    Ok(())
}

/// One-time migration: seed the database durable state from a legacy YAML log.
pub fn import_log_yaml(conn: &Connection, log_path: &Path) -> Result<Option<Json>> {
    if let Some(durable) = load_durable(conn)? {
        return Ok(Some(durable));
    }
    if !log_path.is_file() {
        return Ok(None);
    }
    let durable: Json = serde_yaml::from_str(&std::fs::read_to_string(log_path)?)?;
    let durable = if durable.is_null() { Json::Object(Map::new()) } else { durable };
    if !durable.is_object() {
        return Err(LoopError::invalid("Character log must be a YAML mapping"));
    }
    save_durable(conn, &durable)?;
    Ok(Some(durable))
}

/// Publish committed memories into the database durable state.
pub fn mirror_memories_durable(conn: &Connection, entries: &[Json], character_id: Option<&str>) -> Result<bool> {
    let mut durable = match load_durable(conn)? {
        Some(d) => d,
        None => json!({"schema_version": 2, "revision": 0, "memories": {}}),
    };
    if let Some(cid) = character_id {
        if let Some(durable_cid) = get_s(&durable, "character_id") {
            if durable_cid != cid {
                return Err(LoopError::invalid("Character ID mismatch when saving the durable state"));
            }
        }
    }
    let mut changed = false;
    for entry in entries {
        if memory::add_memory(&mut durable, entry)? {
            changed = true;
        }
    }
    if changed {
        save_durable(conn, &durable)?;
    }
    Ok(changed)
}

use simulacra_memory::golem_memory as memory;

/// Merge host-approved goal amendments into the database durable state.
pub fn merge_goal_updates_durable(conn: &Connection, changes: &Json, character_id: Option<&str>) -> Result<bool> {
    let mut durable = match load_durable(conn)? {
        Some(d) => d,
        None => json!({"schema_version": 2, "revision": 0, "goal_updates": {}}),
    };
    if let Some(cid) = character_id {
        if let Some(durable_cid) = get_s(&durable, "character_id") {
            if durable_cid != cid {
                return Err(LoopError::invalid("Cannot write goal updates to a different character's durable state"));
            }
        }
    }
    let changes_obj = changes.as_object().cloned().unwrap_or_default();
    let mut changed = false;
    {
        let durable_obj = durable.as_object_mut().unwrap();
        let updates = durable_obj.entry("goal_updates".to_string()).or_insert(Json::Object(Map::new()));
        let updates_obj = updates.as_object_mut().unwrap();
        for (goal_id, fields) in &changes_obj {
            let entry = updates_obj.entry(goal_id.clone()).or_insert(Json::Object(Map::new()));
            let entry_obj = entry.as_object_mut().unwrap();
            if let Some(text) = fields.as_str() {
                entry_obj.insert("objective".to_string(), json!(text));
                changed = true;
                continue;
            }
            if let Some(fields_obj) = fields.as_object() {
                for (k, v) in fields_obj {
                    if entry_obj.get(k) != Some(v) {
                        entry_obj.insert(k.clone(), v.clone());
                        changed = true;
                    }
                }
            }
        }
    }
    if changed {
        let durable_obj = durable.as_object_mut().unwrap();
        let rev = durable_obj.get("revision").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        durable_obj.insert("revision".to_string(), json!(rev));
        durable_obj.insert(
            "updated_at".to_string(),
            json!(crate::now_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        );
        save_durable(conn, &durable)?;
    }
    Ok(changed)
}

pub fn pending_log_entries(conn: &Connection) -> Result<Vec<Json>> {
    let mut rows = conn.prepare("SELECT entry FROM memory_log_queue ORDER BY rowid")?;
    let raw = rows
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(raw
        .into_iter()
        .map(|s| serde_json::from_str(&s).map_err(LoopError::from))
        .collect::<Result<Vec<_>>>()?)
}

/// Locate a character under a shared state root without a process-wide active character.
pub fn character_database(characters_dir: &Path, character_id: &str) -> Result<PathBuf> {
    let re = regex::Regex::new(r"^[a-z0-9][a-z0-9_-]*$").unwrap();
    if !re.is_match(character_id) {
        return Err(LoopError::invalid(
            "Use a lowercase character ID containing letters, digits, underscores or hyphens",
        ));
    }
    let root = characters_dir.canonicalize().unwrap_or_else(|_| characters_dir.to_path_buf());
    let path = root.join(character_id).join("runtime.sqlite3");
    // Python's Path.resolve() is non-strict: a not-yet-created path resolves
    // to its absolute form, which already equals `path` here.
    let resolved = path.canonicalize().unwrap_or_else(|_| path.clone());
    if resolved != path {
        return Err(LoopError::invalid("Character runtime directories and databases must have distinct physical paths"));
    }
    if path.exists() {
        if let Ok(meta) = std::fs::metadata(&path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(LoopError::invalid(
                        "Character runtime directories and databases must have distinct physical paths",
                    ));
                }
            }
        }
    }
    Ok(path)
}

pub fn check_character_files(config: &Json, card: &Json, durable: Option<&Json>) -> Result<()> {
    let Some(owner) = get_s(config, "character_id") else { return Ok(()) };
    let identity = get_s(card, "character_id")
        .map(|s| s.to_string())
        .or_else(|| get_s(config, "slug").map(|s| s.to_string()))
        .or_else(|| {
            get_s(card, "call_name")
                .or_else(|| get_s(card, "name"))
                .map(|n| n.to_lowercase())
        })
        .unwrap_or_default();
    if identity != owner {
        return Err(LoopError::invalid(format!(
            "Card identity {identity:?} does not match character ID {owner:?}"
        )));
    }
    if let Some(log) = get_s(config, "log") {
        let _ = log;
        let durable_id = durable.and_then(|d| get_s(d, "character_id"));
        if durable_id.is_none() {
            return Err(LoopError::invalid(format!("Durable log must declare character_id: {owner}")));
        }
        if durable_id != Some(owner) {
            return Err(LoopError::invalid(format!(
                "Character ID mismatch between card and durable log: {:?} != {owner:?}",
                durable_id
            )));
        }
    }
    let history_id = config.pointer("/history/character_id").and_then(|v| v.as_str());
    if let Some(h) = history_id {
        if h != owner {
            return Err(LoopError::invalid("Character ID mismatch in runtime history"));
        }
    }
    Ok(())
}

/// Read a JSON object from a file path, or stdin when path is "-".
pub fn read_object(path: &str) -> Result<Json> {
    let text = if path == "-" {
        use std::io::Read;
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        buf
    } else {
        std::fs::read_to_string(path)?
    };
    let value: Json = serde_json::from_str(&text)?;
    if !value.is_object() {
        return Err(LoopError::invalid(format!("{path} must contain a JSON object")));
    }
    Ok(value)
}

/// Delete activity/recall/ledger rows for a finished deletion.
pub fn clear_activity_and_archive(conn: &Connection) -> Result<()> {
    conn.execute("PRAGMA secure_delete=ON", [])?;
    conn.execute("DELETE FROM activities", [])?;
    if table_exists(conn, "host_notes")? {
        conn.execute("DELETE FROM host_notes", [])?;
    }
    if table_exists(conn, "recall_cards")? {
        for table in ["recall_cards", "memory_cues", "authored_recall_version", "notebook"] {
            conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if table_exists(conn, "memory_log_queue")? {
        conn.execute("DELETE FROM memory_log_queue", [])?;
    }
    if table_exists(conn, "memories")? {
        conn.execute("DELETE FROM memories", [])?;
    }
    if table_exists(conn, "relationships")? {
        conn.execute("DELETE FROM relationships", [])?;
    }
    for table in ["episode_terms", "memory_terms", "behavior_branches", "behavior_delivery", "behavior_requests"] {
        if table_exists(conn, table)? {
            conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if table_exists(conn, "request_archive")? {
        conn.execute("DELETE FROM request_archive", [])?;
    }
    Ok(())
}

pub fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", params![name], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok())
}

/// Losslessly archive resolved/failed requests; never touch active or queued work.
/// C1: compress with zlib at level 9, matching Python's
/// `zlib.compress(data, level=9)` byte-for-byte in format (raw zlib stream).
pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data).expect("zlib write to Vec cannot fail");
    enc.finish().expect("zlib finish")
}

/// C1: decompress an archive blob. Accepts a raw zlib stream (Python and
/// current Rust) and legacy `RAW1`-framed plain bytes written by earlier Rust.
pub fn zlib_decompress(blob: &[u8]) -> Result<Vec<u8>> {
    use flate2::read::ZlibDecoder;
    use std::io::Read;
    if blob.starts_with(b"RAW1") {
        return Ok(blob[4..].to_vec());
    }
    let mut out = Vec::new();
    ZlibDecoder::new(blob)
        .read_to_end(&mut out)
        .map_err(|e| LoopError::invalid(format!("archive blob is neither zlib nor RAW1: {e}")))?;
    Ok(out)
}

pub fn compact_event_requests(conn: &Connection, apply: bool) -> Result<Json> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS request_archive (event_id TEXT PRIMARY KEY, compressed BLOB NOT NULL, FOREIGN KEY(event_id) REFERENCES events(id))",
        [],
    )?;
    let mut rows = conn.prepare(
        "SELECT id, request FROM events WHERE status IN ('resolved','failed') AND request IS NOT NULL AND id NOT IN (SELECT event_id FROM request_archive)",
    )?;
    let collected: Vec<(String, String)> = rows
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let original: usize = collected.iter().map(|(_, r)| r.len()).sum();
    if apply {
        for (id, request) in &collected {
            let data: Json = serde_json::from_str(request)?;
            // C1: lossless archive is a raw zlib stream at level 9, identical
            // to Python's zlib.compress(..., 9) — no framing prefix.
            let blob = zlib_compress(request.as_bytes());
            conn.execute("INSERT INTO request_archive VALUES (?, ?)", params![id, blob])?;
            // Keep the evidence used by recalculate_expectations and recent_events.
            let slim_keys = ["at", "assessment", "body_response", "physical_intensity", "behavior_resolution", "behavior_model_ms", "sensory_memory_cues"];
            let mut slim = Map::new();
            for key in slim_keys {
                if let Some(v) = data.get(key) {
                    slim.insert(key.to_string(), v.clone());
                }
            }
            if let Some(intensity) = data.pointer("/tick/psychosomatic_snapshot/affective_state/emotional_intensity") {
                slim.insert("emotional_intensity".to_string(), intensity.clone());
            }
            conn.execute(
                "UPDATE events SET request=? WHERE id=?",
                params![serde_json::to_string(&Json::Object(slim))?, id],
            )?;
        }
    }
    Ok(json!({
        "eligible": collected.len(),
        "request_bytes": original,
        "archived": apply,
        "note": "Run VACUUM separately after making a database backup to reclaim file space",
    }))
}

pub const COMPACTION_INTERVAL_HOURS: f64 = 48.0;

/// Compress resolved event requests at most once per compaction interval and
/// checkpoint the WAL. Returns the compaction record when it ran, else None.
pub fn maybe_compact_database(conn: &Connection, config: &mut Json, now: DateTime<Utc>) -> Result<Option<Json>> {
    let interval = match config.get("compaction_interval_hours").and_then(|v| v.as_f64()) {
        Some(v) if v > 0.0 => v,
        _ => COMPACTION_INTERVAL_HOURS,
    };
    if let Some(last) = get_s(config, "last_compaction_at") {
        if let Ok(last_dt) = crate::parse_event_time_str(last) {
            if (now - last_dt).num_seconds() < (interval * 3600.0) as i64 {
                return Ok(None);
            }
        }
    }
    let result = compact_event_requests(conn, true)?;
    let record = json!({
        "at": crate::py_isoformat(now),
        "archived": result["eligible"],
        "request_bytes": result["request_bytes"],
        "interval_hours": interval,
    });
    config.as_object_mut().unwrap().insert("last_compaction_at".to_string(), json!(crate::py_isoformat(now)));
    config.as_object_mut().unwrap().insert("last_compaction".to_string(), record.clone());
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
    Ok(Some(record))
}

/// The receipt for an already finished event, or None while still active.
pub fn completed_event(conn: &Connection, event_id: &str) -> Result<Option<Json>> {
    let row = conn
        .query_row(
            "SELECT status, decision, json_extract(request, '$.behavior_resolution.status') AS behavior_status, json_extract(request, '$.behavior_resolution.action_id') AS world_action_id, json_extract(request, '$.behavior_resolution.next_wake_at') AS next_wake_at FROM events WHERE id=?",
            params![event_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((status, decision, behavior_status, world_action_id, next_wake_at)) = row else {
        return Ok(None);
    };
    if !["resolved", "failed", "cancelled"].contains(&status.as_str()) {
        return Ok(None);
    }
    let decision: Json = serde_json::from_str(decision.as_deref().unwrap_or("{}"))?;
    let mut receipt = Map::new();
    receipt.insert("id".to_string(), json!(event_id));
    receipt.insert("status".to_string(), json!(status));
    if let Some(next) = next_wake_at {
        receipt.insert("next_wake_at".to_string(), json!(next));
    }
    if let Some(error) = decision.get("error") {
        receipt.insert("error".to_string(), error.clone());
    }
    if let Some(reply) = decision.get("reply").filter(|r| r.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)) {
        if world_action_id.is_some() || !matches!(behavior_status.as_deref(), Some("blocked") | Some("unavailable")) {
            receipt.insert("reply".to_string(), reply.clone());
        }
    }
    Ok(Some(Json::Object(receipt)))
}

/// The most recent resolved incoming event at or before `at` (optionally per speaker).
pub fn last_incoming(conn: &Connection, at: f64, speaker: Option<&str>) -> Result<Option<Json>> {
    let speaker_sql = event_speaker_sql();
    let (sql, params): (String, Vec<Box<dyn rusqlite::ToSql>>) = match speaker {
        Some(sp) => (
            format!(
                "SELECT id, due, json_extract(input,'$.topic') AS topic FROM events WHERE {RESOLVED_INCOMING} AND due <= ? AND {speaker_sql}=? ORDER BY due DESC,rowid DESC LIMIT 1"
            ),
            vec![Box::new(at), Box::new(sp.to_string())],
        ),
        None => (
            format!("SELECT id, due, json_extract(input,'$.topic') AS topic FROM events WHERE {RESOLVED_INCOMING} AND due <= ? ORDER BY due DESC,rowid DESC LIMIT 1"),
            vec![Box::new(at)],
        ),
    };
    let row = conn
        .query_row(&sql, rusqlite::params_from_iter(params.iter()), |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "due": r.get::<_, f64>(1)?,
                "topic": r.get::<_, Option<String>>(2)?,
            }))
        })
        .optional()?;
    Ok(row)
}

/// Ledger contract: the events table is the append-mostly source of truth.
/// Cross-table references to events(id) are by convention (not enforced FKs)
/// except request_archive.event_id. Status/request/decision update in place;
/// request compaction rewrites events.request in place (original preserved in
/// request_archive.compressed). Deletion paths exist for lifecycle transitions.
pub const LEDGER_CONTRACT: &str = r#"{
  "events": {
    "role": "append-mostly ledger; status/request/decision update in place",
    "references_from": [
      "observations.event_id",
      "memories.event_id",
      "activities.start_event_id",
      "activities.due_event_id",
      "activities.end_event_id",
      "notebook.event_id",
      "decision_residue.event_id",
      "request_archive.event_id (enforced FK)"
    ]
  },
  "request_archive": {
    "role": "zlib-compressed originals of compacted events.request; append-only"
  }
}"#;

/// Run SQLite integrity_check, FK audit, and ledger sanity on one database.
pub fn integrity_check(db: &std::path::Path) -> Result<Json> {
    let db = db.to_path_buf();
    if !db.is_file() {
        return Err(crate::LoopError::invalid(format!("Database not found: {}", db.display())));
    }
    let conn = Connection::open(&db)?;
    let mut result = json!({"database": db.display().to_string()});

    let mut ic_stmt = conn.prepare("PRAGMA integrity_check")?;
    let ic: Vec<String> = ic_stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    let integrity_ok = ic.iter().all(|s| s == "ok");
    result["integrity_check"] = json!(ic);
    result["integrity_ok"] = json!(integrity_ok);

    let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let fk_rows: Vec<Json> = fk_stmt
        .query_map([], |r| {
            Ok(json!({
                "table": r.get::<_, String>(0)?,
                "rowid": r.get::<_, i64>(1)?,
                "parent": r.get::<_, String>(2)?,
                "fkid": r.get::<_, i64>(3)?,
            }))
        })?
        .collect::<std::result::Result<_, _>>()?;
    result["foreign_key_violations"] = json!(fk_rows);
    result["foreign_keys_ok"] = json!(fk_rows.is_empty());

    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    result["tables"] = json!(tables);

    if conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE name='events' AND type='table'", [], |r| r.get::<_, i64>(0),
    ).is_ok() {
        let mut counts = Map::new();
        for status in ["queued", "pending", "resolved", "failed", "maintained", "cancelled"] {
            let n: i64 = conn.query_row(
                "SELECT count(*) FROM events WHERE status=?", params![status], |r| r.get(0),
            )?;
            counts.insert(status.to_string(), json!(n));
        }
        let total: i64 = conn.query_row("SELECT count(*) FROM events", [], |r| r.get(0))?;
        counts.insert("total".to_string(), json!(total));
        result["event_counts"] = Json::Object(counts);
        let dangling: i64 = conn.query_row(
            "SELECT count(*) FROM events WHERE status='pending' AND (request IS NULL OR request='')", [], |r| r.get(0),
        )?;
        result["pending_without_request"] = json!(dangling);
    }

    result["ok"] = json!(integrity_ok && fk_rows.is_empty());
    result["ledger_contract"] = serde_json::from_str(LEDGER_CONTRACT).unwrap_or(json!({}));
    Ok(result)
}

/// Reconstruct memories from resolved event decisions in the ledger.
pub fn rebuild_state_from_ledger(db: &std::path::Path) -> Result<Json> {
    let conn = runtime_connection(db)?;
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT id, decision FROM events WHERE status='resolved' AND decision IS NOT NULL")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let events_scanned = rows.len();
    let mut rebuilt = 0i64;
    for (event_id, decision_str) in &rows {
        let Ok(decision) = serde_json::from_str::<Json>(decision_str) else { continue };
        let Some(remember) = decision.get("remember") else { continue };
        let items: Vec<&Json> = match remember {
            Json::Object(_) => vec![remember],
            Json::Array(a) => a.iter().collect(),
            _ => continue,
        };
        for item in items {
            let summary = item.get("summary").and_then(|s| s.as_str())
                .or_else(|| item.get("text").and_then(|s| s.as_str()))
                .or_else(|| item.get("content").and_then(|s| s.as_str()))
                .unwrap_or("");
            if summary.is_empty() { continue; }
            let mem_id = item.get("id").and_then(|s| s.as_str()).unwrap_or("").to_string();
            let mem_id = if mem_id.is_empty() { format!("mem:{event_id}") } else { mem_id };
            let kind = item.get("kind").and_then(|s| s.as_str()).unwrap_or("detailed");
            let reason = item.get("reason").and_then(|s| s.as_str()).unwrap_or("Rebuilt from ledger");
            let cues = item.get("cues").cloned().unwrap_or(json!([]));
            let at = item.get("at").and_then(|s| s.as_str()).unwrap_or(event_id).to_string();
            conn.execute(
                "INSERT OR IGNORE INTO memories (id, kind, summary, reason, cues, created_at, event_id) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![mem_id, kind, summary, reason, serde_json::to_string(&cues)?, at, event_id],
            )?;
            rebuilt += 1;
        }
    }
    Ok(json!({
        "database": db.display().to_string(),
        "events_scanned": events_scanned,
        "memories_rebuilt": rebuilt,
    }))
}

/// Detect and repair divergence between the memories table and durable_state.
pub fn reconcile_memory_stores(conn: &Connection) -> Result<Json> {
    let mut durable = load_durable(conn)?.unwrap_or_else(|| json!({
        "schema_version": 2, "revision": 0, "memories": {}
    }));
    let table_rows: Vec<(String, String, String, String, String, String)> = conn
        .prepare("SELECT id, kind, summary, reason, cues, created_at FROM memories")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let table_ids: std::collections::HashSet<&str> = table_rows.iter().map(|r| r.0.as_str()).collect();

    let durable_memories = durable.get("memories").cloned().unwrap_or(json!({}));
    let mut durable_ids = std::collections::HashSet::new();
    if let Some(obj) = durable_memories.as_object() {
        for (_kind, list) in obj {
            if let Some(arr) = list.as_array() {
                for entry in arr {
                    if let Some(id) = entry.get("id").and_then(|s| s.as_str()) {
                        durable_ids.insert(id.to_string());
                    }
                }
            }
        }
    }

    let missing_in_durable: Vec<&str> = table_ids.iter().filter(|id| !durable_ids.contains(**id)).copied().collect();
    let missing_in_table: Vec<&String> = durable_ids.iter().filter(|id| !table_ids.contains(id.as_str())).collect();

    let mut repaired = 0i64;
    for row in &table_rows {
        if missing_in_durable.contains(&row.0.as_str()) {
            let entry = json!({
                "id": row.0, "kind": row.1, "summary": row.2, "reason": row.3,
                "cues": serde_json::from_str::<Json>(&row.4).unwrap_or(json!([])),
                "at": row.5,
            });
            if sim_mem_add_memory(&mut durable, &entry) {
                repaired += 1;
            }
        }
    }
    if repaired > 0 {
        save_durable(conn, &durable)?;
    }

    let in_sync = missing_in_durable.is_empty() && missing_in_table.is_empty();
    Ok(json!({
        "table_entries": table_ids.len(),
        "durable_entries": durable_ids.len(),
        "missing_in_durable": missing_in_durable.len(),
        "missing_in_table": missing_in_table.len(),
        "repaired": repaired,
        "in_sync": in_sync,
    }))
}

fn sim_mem_add_memory(durable: &mut Json, entry: &Json) -> bool {
    simulacra_memory::golem_memory::add_memory(durable, entry).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)").unwrap();
        conn.execute_batch("CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT)").unwrap();
        conn
    }

    #[test]
    fn character_database_validates_ids() {
        let dir = std::env::temp_dir();
        assert!(character_database(&dir, "ava").is_ok());
        assert!(character_database(&dir, "Ava").is_err());
        assert!(character_database(&dir, "-bad").is_err());
        assert!(character_database(&dir, "a b").is_err());
    }

    #[test]
    fn durable_round_trip_and_goal_merge() {
        let conn = mem_db();
        assert!(load_durable(&conn).unwrap().is_none());
        save_durable(&conn, &json!({"schema_version": 2, "revision": 0, "memories": {}})).unwrap();
        let durable = load_durable(&conn).unwrap().unwrap();
        assert_eq!(durable["schema_version"], json!(2));
        let changed = merge_goal_updates_durable(&conn, &json!({"g1": {"progress": "half"}}), None).unwrap();
        assert!(changed);
        let durable = load_durable(&conn).unwrap().unwrap();
        assert_eq!(durable["goal_updates"]["g1"]["progress"], json!("half"));
        assert_eq!(durable["revision"], json!(1));
    }

    #[test]
    fn mirror_memories_durable_merges_entries() {
        let conn = mem_db();
        save_durable(&conn, &json!({"schema_version": 2, "revision": 0, "memories": {}})).unwrap();
        let entries = vec![json!({"id": "m1", "kind": "detailed", "summary": "s", "reason": "r", "cues": ["c"]})];
        assert!(mirror_memories_durable(&conn, &entries, None).unwrap());
        let durable = load_durable(&conn).unwrap().unwrap();
        assert_eq!(durable["memories"]["detailed"][0]["id"], json!("m1"));
        // Idempotent replay changes nothing.
        assert!(!mirror_memories_durable(&conn, &entries, None).unwrap());
    }

    #[test]
    fn completed_event_receipt() {
        let conn = mem_db();
        conn.execute(
            "INSERT INTO events (id, due, input, status, request, decision) VALUES ('e1', 1.0, '{}', 'resolved', ?, ?)",
            params![r#"{"behavior_resolution": {"status": "selected"}}"#, r#"{"reply": "hi"}"#],
        )
        .unwrap();
        let receipt = completed_event(&conn, "e1").unwrap().unwrap();
        assert_eq!(receipt["id"], json!("e1"));
        assert_eq!(receipt["status"], json!("resolved"));
        assert_eq!(receipt["reply"], json!("hi"));
        // Blocked behavior suppresses the reply.
        conn.execute(
            "INSERT INTO events (id, due, input, status, request, decision) VALUES ('e2', 1.0, '{}', 'resolved', ?, ?)",
            params![r#"{"behavior_resolution": {"status": "blocked"}}"#, r#"{"reply": "hi"}"#],
        )
        .unwrap();
        let receipt = completed_event(&conn, "e2").unwrap().unwrap();
        assert!(receipt.get("reply").is_none());
        assert!(completed_event(&conn, "missing").unwrap().is_none());
    }

    #[test]
    fn compact_event_requests_slims_resolved_only() {
        let conn = mem_db();
        conn.execute(
            "INSERT INTO events (id, due, input, status, request) VALUES ('e1', 1.0, '{}', 'resolved', ?)",
            params![r#"{"at": "t", "tick": {"psychosomatic_snapshot": {"affective_state": {"emotional_intensity": 42}}}, "big": "payload"}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events (id, due, input, status, request) VALUES ('e2', 1.0, '{}', 'queued', '{}')",
            [],
        )
        .unwrap();
        let result = compact_event_requests(&conn, true).unwrap();
        assert_eq!(result["eligible"], json!(1));
        let request: String = conn.query_row("SELECT request FROM events WHERE id='e1'", [], |r| r.get(0)).unwrap();
        let slim: serde_json::Value = serde_json::from_str(&request).unwrap();
        assert_eq!(slim["emotional_intensity"], json!(42));
        assert!(slim.get("big").is_none());
        let archived: i64 = conn.query_row("SELECT count(*) FROM request_archive", [], |r| r.get(0)).unwrap();
        assert_eq!(archived, 1);
    }
}
