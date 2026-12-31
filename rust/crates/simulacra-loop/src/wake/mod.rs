//! Host facade for the Golem loop (port of `golem_loop.py`):
//! `wake_character`, host-context binding, boundary/abuse handling, and the
//! scheduling entry points. The CLI lives in [`cli`]; provisioning in
//! [`provision`]; command dispatch in [`cli::execute`].

pub mod cli;
pub mod provision;

pub use cli::{execute, main, CliArgs};
pub use provision::{initialize_character, initialize_profile};

use crate::cache::runtime_config;
use crate::db::{
    self, clear_activity_and_archive, completed_event, ensure_activity_schema, staged_transaction,
};
use crate::lifecycle::{advance, enqueue, maintain_scheduled_sleep, resolve, wake_status};
use crate::projection::{decision_context, pending_request, prompt_cache_split_latched};
use crate::{arr, Json, LoopError, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Small local crypto/format helpers (no external crates available).
// ---------------------------------------------------------------------------

/// SHA-256 hex digest (self-contained implementation).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// Validate and normalize a UUID string (lowercase, hyphenated, nonzero).
pub fn context_guid(value: &str) -> Result<String> {
    let v = value.trim();
    let groups = [8usize, 4, 4, 4, 12];
    let mut pos = 0;
    let mut parts = Vec::new();
    let mut nonzero = false;
    for g in groups {
        if pos > 0 {
            if v.as_bytes()[pos] != b'-' {
                return Err(LoopError::invalid("Host context GUID must be a UUID"));
            }
            pos += 1;
        }
        if pos + g > v.len() {
            return Err(LoopError::invalid("Host context GUID must be a UUID"));
        }
        let part = &v[pos..pos + g];
        if !part.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(LoopError::invalid("Host context GUID must be a UUID"));
        }
        if part.chars().any(|c| c != '0') {
            nonzero = true;
        }
        parts.push(part.to_ascii_lowercase());
        pos += g;
    }
    if pos != v.len() {
        return Err(LoopError::invalid("Host context GUID must be a UUID"));
    }
    if !nonzero {
        return Err(LoopError::invalid("Host context GUID must be nonzero"));
    }
    Ok(parts.join("-"))
}

pub(crate) fn get_str<'a>(v: &'a Json, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str())
}

pub(crate) fn merge_tag_json(tag: &Json, mut v: Json) -> Json {
    if let (Some(obj), Some(tag_obj)) = (v.as_object_mut(), tag.as_object()) {
        for (k, val) in tag_obj {
            obj.insert(k.clone(), val.clone());
        }
    }
    v
}

// ---------------------------------------------------------------------------
// Host context binding.
// ---------------------------------------------------------------------------

/// A host context manifest source: a fixed path or a callback returning one.
pub enum ContextFile {
    Path(PathBuf),
    Callback(Box<dyn Fn() -> Option<PathBuf>>),
}

impl ContextFile {
    fn resolve(&self) -> Option<PathBuf> {
        match self {
            ContextFile::Path(p) => Some(p.clone()),
            ContextFile::Callback(f) => f(),
        }
    }
}

/// Verify a trusted host loader's manifest outside the model packet.
pub fn verify_host_context(config: &Json, context_file: Option<&ContextFile>) -> Result<()> {
    let Some(expected) = get_str(config, "host_context_guid") else {
        if context_file.is_some() {
            return Err(LoopError::invalid("Register a host context GUID for this profile first"));
        }
        return Ok(());
    };
    let Some(path) = context_file.and_then(|c| c.resolve()) else {
        return Err(LoopError::invalid("This character requires a host context file"));
    };
    let text = std::fs::read_to_string(&path).map_err(|_| LoopError::invalid("Cannot read host context file"))?;
    let manifest: Json = serde_json::from_str(&text).map_err(|_| LoopError::invalid("Cannot read host context file"))?;
    let manifest_obj = manifest.as_object().ok_or_else(|| LoopError::invalid("Cannot read host context file"))?;
    let guid_ok = manifest_obj
        .get("context_guid")
        .and_then(|g| g.as_str())
        .map(context_guid)
        .transpose()?
        == Some(expected.to_string());
    if manifest_obj.get("character_id").and_then(|c| c.as_str()) != get_str(config, "character_id") || !guid_ok {
        return Err(LoopError::invalid("Host context GUID does not match the character binding"));
    }
    Ok(())
}

/// Bind a trusted context GUID to this character (one-time, immutable).
pub fn bind_host_context(conn: &Connection, config: &mut Json, value: &str) -> Result<Json> {
    if get_str(config, "character_id").is_none() {
        return Err(LoopError::invalid("A host context binding requires a stable character ID"));
    }
    let guid = context_guid(value)?;
    let current = get_str(config, "host_context_guid").map(|s| s.to_string());
    if current.as_deref() == Some(guid.as_str()) {
        return Ok(json!({"status": "bound"}));
    }
    if current.is_some() {
        return Err(LoopError::invalid("This character already has a different host context binding"));
    }
    if conn
        .query_row("SELECT 1 FROM events WHERE status='pending' LIMIT 1", [], |r| r.get::<_, i64>(0))
        .is_ok()
    {
        return Err(LoopError::invalid("Finish the pending turn before binding a host context"));
    }
    config.as_object_mut().unwrap().insert("host_context_guid".to_string(), json!(guid));
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
    Ok(json!({"status": "bound"}))
}

// ---------------------------------------------------------------------------
// Transactions.
// ---------------------------------------------------------------------------

/// Run `f` inside one BEGIN IMMEDIATE transaction on a fresh connection,
/// then optionally publish queued memories.
pub fn with_transaction<T>(db: &Path, mirror: bool, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let conn = db::runtime_connection(db)?;
    let out = staged_transaction(&conn, f)?;
    if mirror {
        db::flush_memory_log(&conn)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Scheduling entry points.
// ---------------------------------------------------------------------------

/// Run Golem's scheduled maintenance for a trusted, explicitly routed profile.
pub fn maintain_character(db: &Path, character_id: &str) -> Result<Json> {
    let db = db
        .canonicalize()
        .map_err(|_| LoopError::invalid("Maintenance requires an existing database and a character ID"))?;
    if character_id.is_empty() {
        return Err(LoopError::invalid("Maintenance requires an existing database and a character ID"));
    }
    with_transaction(&db, false, |conn| {
        ensure_activity_schema(conn)?;
        let mut config = runtime_config(conn, None)?;
        if get_str(&config, "character_id") != Some(character_id) {
            return Err(LoopError::invalid("Character ID does not match the selected database"));
        }
        if let Some(lifecycle) = get_str(&config, "lifecycle") {
            return Ok(json!({"status": lifecycle}));
        }
        maintain_scheduled_sleep(conn, &mut config, Utc::now())
    })
}

/// Read scheduling metadata on a trusted route before starting a model host.
pub fn check_character_wake(db: &Path, character_id: Option<&str>, require_profile: bool) -> Result<Json> {
    let database = db.canonicalize().map_err(|_| LoopError::invalid("Database not found"))?;
    let conn = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    // Use one snapshot for the runtime, queue and delivery checks. Avoid
    // runtime_config here because it may migrate or adopt the profile.
    conn.execute_batch("BEGIN")?;
    let row = conn
        .query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0))
        .optional()?
        .ok_or_else(|| LoopError::invalid("Initialize the character database first"))?;
    let config: Json = serde_json::from_str(&row)?;
    if config.get("character_id").and_then(|c| c.as_str()) != character_id {
        return Err(LoopError::invalid("Character ID does not match the selected database"));
    }
    if require_profile && !config.get("profile").and_then(|p| p.as_bool()).unwrap_or(false) && config.get("lifecycle").is_none() {
        return Err(LoopError::invalid("Use --db for this legacy runtime or import it into a new character directory"));
    }
    if config.get("profile").and_then(|p| p.as_bool()).unwrap_or(false)
        && database.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) != character_id
    {
        return Err(LoopError::invalid("Profile database must stay in its character's directory"));
    }
    wake_status(&conn, &config, Utc::now())
}

// ---------------------------------------------------------------------------
// Abuse / boundary handling.
// ---------------------------------------------------------------------------

pub(crate) fn finish_deletion(db: &Path, conn: &Connection, config: &Json) -> Result<()> {
    clear_activity_and_archive(conn)?;
    conn.execute("DELETE FROM observations", [])?;
    conn.execute("DELETE FROM events", [])?;
    // Only names validated at provisioning enter this manifest. Never traverse directories.
    for name in arr(config.get("owned_files").unwrap_or(&Json::Null)) {
        if let Some(name) = name.as_str() {
            let path = db.parent().unwrap().join(name);
            if path.is_symlink() || (path.exists() && !path.is_file()) {
                return Err(LoopError::invalid(format!("Character file changed type during deletion: {name}")));
            }
            let _ = std::fs::remove_file(&path);
        }
    }
    let mut tombstone = Map::new();
    if let Some(cid) = config.get("character_id") {
        tombstone.insert("character_id".to_string(), cid.clone());
    }
    tombstone.insert("lifecycle".to_string(), json!("deleted"));
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&Json::Object(tombstone))?])?;
    Ok(())
}

/// Record a host-confirmed incident. Actor and event IDs come from the trusted transport.
pub fn report_abuse(db: &Path, actor_id: &str, event_id: &str) -> Result<Json> {
    let db = db.canonicalize().map_err(LoopError::Io)?;
    if actor_id.trim().is_empty() || event_id.trim().is_empty() {
        return Err(LoopError::invalid("A confirmed incident requires stable actor and event IDs"));
    }
    let actor = sha256_hex(actor_id.as_bytes());
    let incident = sha256_hex(event_id.as_bytes());
    let mut status = with_transaction(&db, true, |conn| {
        ensure_activity_schema(conn)?;
        let mut config = runtime_config(conn, None)?;
        let status = config.get("lifecycle").and_then(|l| l.as_str()).map(|s| s.to_string());
        if status.as_deref() == Some("deleted") {
            return Ok(status.unwrap());
        }
        if status.as_deref() != Some("deleting") {
            let previous = config.get("abuse_incidents").and_then(|i| i.get(&actor)).cloned();
            config.as_object_mut().unwrap().insert("lifecycle".to_string(), json!("ended"));
            let owned_files = config.get("owned_files").is_some();
            if previous.is_some() && previous != Some(json!(incident)) && owned_files {
                conn.execute_batch("PRAGMA secure_delete=ON")?;
                let mut minimal = Map::new();
                for key in ["owned_files", "character_id"] {
                    if let Some(v) = config.get(key) {
                        minimal.insert(key.to_string(), v.clone());
                    }
                }
                minimal.insert("lifecycle".to_string(), json!("deleting"));
                config = Json::Object(minimal);
            } else {
                let incidents = config
                    .as_object_mut()
                    .unwrap()
                    .entry("abuse_incidents".to_string())
                    .or_insert(Json::Object(Map::new()));
                incidents.as_object_mut().unwrap().insert(actor.clone(), json!(incident));
                conn.execute("UPDATE events SET status='cancelled', request=NULL WHERE status IN ('pending','queued')", [])?;
            }
            conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        }
        Ok(config.get("lifecycle").and_then(|l| l.as_str()).unwrap_or("").to_string())
    })?;
    if status == "deleting" {
        with_transaction(&db, true, |conn| {
            let config = runtime_config(conn, None)?;
            if get_str(&config, "lifecycle") == Some("deleting") {
                finish_deletion(&db, conn, &config)?;
            }
            Ok(())
        })?;
        status = "deleted".to_string();
    }
    Ok(json!({"status": status}))
}

/// Host boundary assessment for an incoming message on a deletion-enabled runtime.
pub fn assess_contact(
    db: &Path, event: &Json, actor_id: Option<&str>, screen: &mut dyn FnMut(&Json, &Json) -> Option<Json>,
) -> Result<Option<Json>> {
    let event_id = match get_str(event, "id") {
        Some(id) if !id.trim().is_empty() => id.to_string(),
        _ => return Err(LoopError::invalid("Boundary assessment requires trusted actor and message IDs")),
    };
    let actor_id = match actor_id {
        Some(a) if !a.trim().is_empty() => a,
        _ => return Err(LoopError::invalid("Boundary assessment requires trusted actor and message IDs")),
    };
    let actor = sha256_hex(actor_id.as_bytes());
    let previous = with_transaction(db, true, |conn| {
        let config = runtime_config(conn, None)?;
        let previous = config.pointer("/boundaries").and_then(|b| b.get(&actor)).cloned();
        if let Some(prev) = &previous {
            if prev.get("id").and_then(|i| i.as_str()) == Some(event_id.as_str()) {
                let mut out = Map::new();
                out.insert("status".to_string(), json!(get_str(&config, "lifecycle").unwrap_or("boundary")));
                if let Some(p) = prev.as_object() {
                    for (k, v) in p {
                        out.insert(k.clone(), v.clone());
                    }
                }
                return Ok(Some(Json::Object(out)));
            }
        }
        Ok(None)
    })?;
    if let Some(prev) = previous {
        return Ok(Some(prev));
    }
    let config = with_transaction(db, false, |conn| Ok(runtime_config(conn, None)?))?;
    let previous_boundary = config.pointer("/boundaries").and_then(|b| b.get(&actor)).cloned();
    let verdict = screen(
        event,
        &json!({"previous_boundary": previous_boundary, "status": config.get("lifecycle").cloned().unwrap_or(json!("active"))}),
    );
    let Some(verdict) = verdict else { return Ok(None) };
    if !verdict.is_object() {
        return Err(LoopError::invalid("Expected a host boundary decision or None"));
    }
    if get_str(&verdict, "action") == Some("end_session") {
        return report_abuse(db, actor_id, &event_id).map(Some);
    }
    let reply = match verdict.get("reply") {
        Some(Value::String(r)) if !r.trim().is_empty() => r.clone(),
        _ => return Err(LoopError::invalid("A boundary decision requires set_boundary with a reply, or end_session")),
    };
    if get_str(&verdict, "action") != Some("set_boundary") {
        return Err(LoopError::invalid("A boundary decision requires set_boundary with a reply, or end_session"));
    }
    let out = with_transaction(db, true, |conn| {
        let mut config = runtime_config(conn, None)?;
        if let Some(lifecycle) = get_str(&config, "lifecycle") {
            return Ok(json!({"status": lifecycle}));
        }
        let previous = json!({"id": event_id, "reply": reply});
        config
            .as_object_mut()
            .unwrap()
            .entry("boundaries".to_string())
            .or_insert(Json::Object(Map::new()))
            .as_object_mut()
            .unwrap()
            .insert(actor, previous.clone());
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        let mut out = Map::new();
        out.insert("status".to_string(), json!("boundary"));
        if let Some(prev) = previous.as_object() {
            for (k, v) in prev {
                out.insert(k.clone(), v.clone());
            }
        }
        Ok(Json::Object(out))
    })?;
    Ok(Some(out))
}

/// Merge the host-approved batch of pending goal amendments into durable state.
pub fn commit_goal_updates(db: &Path, character_id: Option<&str>) -> Result<bool> {
    with_transaction(&db.canonicalize().map_err(LoopError::Io)?, true, |conn| {
        let mut config = runtime_config(conn, character_id)?;
        if config.get("lifecycle").is_some() {
            return Err(LoopError::invalid("This character runtime is closed"));
        }
        let Some(changes) = config.get("goal_changes").cloned() else {
            return Ok(false);
        };
        if changes.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            return Ok(false);
        }
        let changed = crate::db::merge_goal_updates_durable(conn, &changes, get_str(&config, "character_id"))?;
        config.as_object_mut().unwrap().remove("goal_changes");
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        Ok(changed)
    })
}

// ---------------------------------------------------------------------------
// wake_character: the host heartbeat loop.
// ---------------------------------------------------------------------------

/// Options for [`wake_character`].
pub struct WakeOptions<'a> {
    pub event: Option<Json>,
    pub max_events: usize,
    pub screen_abuse: Option<&'a mut dyn FnMut(&Json, &Json) -> Option<Json>>,
    pub actor_id: Option<String>,
    pub split_cache: bool,
    pub character_id: Option<String>,
    pub context_file: Option<ContextFile>,
    pub world_snapshot: Option<Json>,
}

impl Default for WakeOptions<'_> {
    fn default() -> Self {
        WakeOptions {
            event: None,
            max_events: 64,
            screen_abuse: None,
            actor_id: None,
            split_cache: false,
            world_snapshot: None,
            character_id: None,
            context_file: None,
        }
    }
}

/// Run a host heartbeat. `decide(request)` returns one JSON-compatible character decision.
///
/// The callback receives the compact decision context: the projection a
/// host prompt needs, without the full tick internals that remain stored in
/// SQLite. Pass `split_cache` for a KV-cache-ready split.
pub fn wake_character(db: &Path, decide: &mut dyn FnMut(&Json) -> Result<Json>, options: &mut WakeOptions) -> Result<Json> {
    let mut adapter = |payload: &Json, _feedback: Option<&str>, budget: &mut usize| {
        *budget = budget.saturating_sub(1);
        decide(payload)
    };
    wake_character_with_feedback(db, &mut adapter, options, 0)
}

/// Like [`wake_character`], but wraps `resolve()` in a retry loop: on
/// `LoopError::Invalid`, calls `decide_with_feedback(payload, Some(error), budget)`
/// again. The callback receives a mutable per-event budget of remaining
/// inference calls (`max_resolve_retries + 1` for each event, reset for the next
/// event) and decrements it on every call, so parse-stage and resolve-stage
/// retries share one budget per event instead of each reading the retry limit.
pub fn wake_character_with_feedback(
    db: &Path,
    decide_with_feedback: &mut dyn FnMut(&Json, Option<&str>, &mut usize) -> Result<Json>,
    options: &mut WakeOptions,
    max_resolve_retries: usize,
) -> Result<Json> {
    let db = db.canonicalize().map_err(|_| LoopError::invalid("Initialize the character database first"))?;
    if options.max_events < 1 {
        return Err(LoopError::invalid("wake_character requires a decision callback and a positive event limit"));
    }
    let conn = db::runtime_connection(&db)?;
    wake_with_connection(&conn, &db, decide_with_feedback, options, max_resolve_retries)
}

fn wake_with_connection(
    conn: &Connection,
    db: &Path,
    decide_with_feedback: &mut dyn FnMut(&Json, Option<&str>, &mut usize) -> Result<Json>,
    options: &mut WakeOptions,
    max_resolve_retries: usize,
) -> Result<Json> {
    let mut owner: Option<String> = None;
    staged_transaction(conn, |conn| {
        ensure_activity_schema(conn)?;
        let config = runtime_config(conn, options.character_id.as_deref())?;
        if get_str(&config, "lifecycle") != Some("deleted") {
            verify_host_context(&config, options.context_file.as_ref())?;
        }
        owner = get_str(&config, "character_id").map(|s| s.to_string());
        if let (Some(owner), Some(event)) = (&owner, &options.event) {
            if event.get("character_id").and_then(|c| c.as_str()).unwrap_or(owner) != owner {
                return Err(LoopError::invalid("Event character ID does not match the selected database"));
            }
        }
        Ok(())
    })?;
    db::flush_memory_log(conn)?;
    let tag = owner.clone().map(|c| json!({"character_id": c})).unwrap_or(Json::Object(Map::new()));

    if let Some(event) = &options.event {
        if get_str(event, "kind") == Some("incoming") {
            let config = runtime_config(conn, None)?;
            if get_str(&config, "lifecycle") == Some("deleted") {
                return Ok(json!({"status": "deleted"}));
            }
            if config.get("owned_files").is_some()
                && options.screen_abuse.is_none()
                && get_str(&config, "lifecycle") != Some("deleting")
            {
                return Err(LoopError::invalid("A deletion-enabled runtime requires a host boundary assessment for incoming turns"));
            }
            if let Some(screen) = options.screen_abuse.as_mut() {
                if get_str(&config, "lifecycle") != Some("deleting") {
                    if let Some(boundary) = assess_contact(db, event, options.actor_id.as_deref(), screen)? {
                        return Ok(merge_tag_json(&tag, boundary));
                    }
                }
            }
        }
    }

    let early = staged_transaction(conn, |conn| {
        let config = runtime_config(conn, None)?;
        if get_str(&config, "lifecycle") != Some("deleted") {
            verify_host_context(&config, options.context_file.as_ref())?;
        }
        if get_str(&config, "lifecycle") == Some("deleting") {
            finish_deletion(db, conn, &config)?;
            return Ok(Some(json!({"status": "deleted"})));
        }
        if let Some(lifecycle) = get_str(&config, "lifecycle") {
            return Ok(Some(json!({"status": lifecycle})));
        }
        if let Some(event) = &options.event {
            enqueue(conn, event, &config["history"], Utc::now(), options.actor_id.as_deref())?;
        }
        Ok(None)
    })?;
    if let Some(early) = early {
        return Ok(early);
    }

    let mut handled: Vec<Json> = Vec::new();
    let mut evaluated = false;
    let lock_path = db.with_file_name(format!("{}.wake.lock", db.file_name().unwrap().to_string_lossy()));
    let _lock = db::FileLock::acquire(&lock_path)?;
    for _ in 0..options.max_events {
        enum Step {
            Request(Json),
            Failed(Json),
            Status(Json),
        }
        let step = staged_transaction(conn, |conn| {
            let config = runtime_config(conn, None)?;
            if let Some(lifecycle) = get_str(&config, "lifecycle") {
                return Ok(Some(Step::Status(json!({"status": lifecycle}))));
            }
            verify_host_context(&config, options.context_file.as_ref())?;
            if handled.is_empty() {
                if let Some(event) = &options.event {
                    if let Some(receipt) = completed_event(conn, get_str(event, "id").unwrap_or(""))? {
                        let mut merged = Map::new();
                        if let Some(r) = receipt.as_object() {
                            for (k, v) in r {
                                merged.insert(k.clone(), v.clone());
                            }
                        }
                        merged.insert("resolved".to_string(), json!(false));
                        return Ok(Some(Step::Status(json!({"events": [merge_tag_json(&tag, Json::Object(merged))]}))));
                    }
                }
            }
            match pending_request(conn)? {
                Some(request) => Ok(Some(Step::Request(request))),
                None => {
                    let mut config = runtime_config(conn, None)?;
                    // Autonomous evaluation only runs on an idle wake: never in
                    // the same batch that already handled an event (user message,
                    // world event, activity). It fires on the following wake instead.
                    let result = advance(conn, &mut config, Utc::now(), handled.is_empty(), !evaluated && handled.is_empty(), options.world_snapshot.as_ref())?;
                    match get_str(&result, "status") {
                        Some("idle") => Ok(None),
                        Some("failed") => Ok(Some(Step::Failed(result))),
                        _ => Ok(pending_request(conn)?.map(Step::Request)),
                    }
                }
            }
        });
        let step = match step {
            Ok(Some(Step::Request(request))) => Step::Request(request),
            Ok(Some(Step::Failed(result))) => {
                handled.push(result);
                continue;
            }
            Ok(Some(Step::Status(status_json))) => return Ok(status_json),
            Ok(None) => break,
            Err(e) => return Err(e),
        };
        let Step::Request(request) = step else { break };
        // The event and body tick are durable before host work starts.
        let event_id = get_str(&request["event"], "id").unwrap_or("").to_string();
        evaluated |= get_str(&request["event"], "trigger") == Some("behavior_timer");
        let payload = if options.split_cache { prompt_cache_split_latched(conn, &request)? } else { decision_context(&request) };
        let mut resolve_error: Option<String> = None;
        // One inference budget per event, shared across parse and resolve
        // retries; reset for the next event.
        let mut budget = max_resolve_retries + 1;
        let (_decision, result) = loop {
            let started = std::time::Instant::now();
            let decision = decide_with_feedback(&payload, resolve_error.as_deref(), &mut budget)?;
            let elapsed_ms = started.elapsed().as_millis() as i64;
            if !decision.is_object() || get_str(&decision, "id") != Some(event_id.as_str()) {
                // A foreign or missing id fails closed: no regeneration, no
                // reassignment, no effects; the pending turn stays intact.
                return Err(LoopError::invalid("Host must return a decision matching the pending event ID"));
            }
            let mut res_out: Option<Json> = None;
            let tx_res = staged_transaction(conn, |conn| {
                let config = runtime_config(conn, None)?;
                if let Some(lifecycle) = get_str(&config, "lifecycle") {
                    return Err(LoopError::invalid(format!("Character lifecycle: {lifecycle}")));
                }
                verify_host_context(&config, options.context_file.as_ref())?;
                let res = resolve(conn, &decision, &config["history"], Utc::now())?;
                if get_str(&request["event"], "trigger") == Some("behavior_timer") {
                    conn.execute(
                        "UPDATE events SET request=json_set(request, '$.behavior_model_ms', ?) WHERE id=?",
                        params![elapsed_ms as f64, &event_id],
                    )?;
                }
                res_out = Some(res);
                Ok(())
            });
            match tx_res {
                Ok(()) => break (decision, res_out.unwrap()),
                Err(err @ LoopError::Invalid(_)) if budget > 0 => {
                    // Regenerate against the same projected request, after
                    // rollback and outside the write transaction. Provider,
                    // binding and storage failures bypass model correction.
                    resolve_error = Some(err.to_string());
                    continue;
                }
                Err(err) => {
                    // Record the failure in the operator queue (separate transaction)
                    // so a dead host leaves a parked trail instead of bricking the character.
                    let park_limit = runtime_config(conn, None)
                        .ok()
                        .and_then(|c| c.get("operator_park_limit").and_then(|v| v.as_i64()))
                        .unwrap_or(3) as u32;
                    let _ = staged_transaction(conn, |conn| {
                        crate::operator_queue::record_failure(
                            conn, &event_id, "resolve", &err.to_string(),
                            &format!("wake:{event_id}"), park_limit, Utc::now(),
                        )?;
                        Ok(())
                    });
                    return Err(err);
                }
            }
        };
        if result.get("remembered").and_then(|r| r.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
            db::flush_memory_log(conn)?;
        }
        handled.push(merge_tag_json(&tag, result));
    }
    Ok(json!({"events": handled}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use serde_json::json;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn context_guid_validates_and_normalizes() {
        assert_eq!(
            context_guid("A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11").unwrap(),
            "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"
        );
        assert!(context_guid("not-a-uuid").is_err());
        assert!(context_guid("00000000-0000-0000-0000-000000000000").is_err());
        assert!(context_guid("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a1").is_err());
    }

    #[test]
    fn verify_host_context_rules() {
        let config = json!({"character_id": "ava", "host_context_guid": "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"});
        assert!(verify_host_context(&json!({"character_id": "ava"}), Some(&ContextFile::Path(PathBuf::from("/tmp/x")))).is_err());
        assert!(verify_host_context(&json!({"character_id": "ava"}), None).is_ok());
        assert!(verify_host_context(&config, None).is_err());
        let dir = std::env::temp_dir().join(format!("wake-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("manifest.json");
        std::fs::write(&manifest, json!({"character_id": "ava", "context_guid": "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11"}).to_string()).unwrap();
        assert!(verify_host_context(&config, Some(&ContextFile::Path(manifest.clone()))).is_ok());
        std::fs::write(&manifest, json!({"character_id": "ava", "context_guid": "b0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"}).to_string()).unwrap();
        assert!(verify_host_context(&config, Some(&ContextFile::Path(manifest))).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bind_host_context_is_one_time() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
             CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT);",
        )
        .unwrap();
        let mut config = json!({"character_id": "ava"});
        conn.execute("INSERT INTO runtime VALUES (1, ?)", params![config.to_string()]).unwrap();
        let out = bind_host_context(&conn, &mut config, "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11").unwrap();
        assert_eq!(out["status"], json!("bound"));
        assert!(bind_host_context(&conn, &mut config, "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11").is_ok());
        assert!(bind_host_context(&conn, &mut config, "b0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11").is_err());
    }
}
