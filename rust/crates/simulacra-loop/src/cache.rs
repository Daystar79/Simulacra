//! Resident character hydration, runtime config, and setup
//! (port of `golem_loop_modules/cache.py`).

use crate::db::{self, ensure_activity_schema, ensure_durable_schema, import_log_yaml, load_durable};
use crate::golem;
use simulacra_memory::recall::cue_occurs;
use simulacra_goals::relationship_memory as relationships;
use crate::{arr, b, get_b, get_i, get_s, obj, s, Json, LoopError, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

lazy_static::lazy_static! {
    /// Resident character instances: the hydrated character survives between
    /// cognitive wakes inside one host process; the database remains the
    /// authoritative identity and health record.
    static ref RESIDENT_CHARACTERS: Mutex<HashMap<String, Json>> = Mutex::new(HashMap::new());
}

fn character_cache_key(config: &Json, card_mtime: Option<u64>, log_mtime: Option<u64>) -> String {
    let card_path = Path::new(get_s(config, "card").unwrap_or(""));
    let log_path = get_s(config, "log").map(PathBuf::from);
    let goal_changes = config.get("goal_changes").cloned().unwrap_or(Json::Object(Map::new()));
    let key = json!([
        card_path.canonicalize().unwrap_or_else(|_| card_path.to_path_buf()).to_string_lossy(),
        log_path.and_then(|p| p.canonicalize().ok()).map(|p| p.to_string_lossy().to_string()),
        config.get("slug"),
        config.get("character_id"),
        card_mtime,
        log_mtime,
        serde_json::to_string(&goal_changes).unwrap_or_default(),
    ]);
    serde_json::to_string(&key).unwrap_or_default()
}

fn ensure_character_cache_table(conn: &Connection) -> Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS character_cache (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)",
        [],
    )?;
    Ok(())
}

/// Read the persisted hydrate for cross-process CLI hosts; None when stale.
fn stored_character_cache(conn: &Connection, key: &str) -> Result<Option<Json>> {
    // A fresh database has no character_cache table yet; treat that (and any
    // read failure) as "no stored cache" rather than an error, matching
    // cached_identity's leniency on read-only paths.
    let row = conn
        .query_row("SELECT data FROM character_cache WHERE id = 1", [], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten();
    let Some(row) = row else { return Ok(None) };
    let stored: Json = serde_json::from_str(&row)?;
    if stored.get("key").and_then(|k| k.as_str()) != Some(key) {
        return Ok(None);
    }
    let inner = stored.get("entry").cloned().unwrap_or(Json::Object(Map::new()));
    Ok(Some(inner))
}

fn store_character_cache(conn: &Connection, key: &str, entry: &Json) -> Result<()> {
    ensure_character_cache_table(conn)?;
    conn.execute(
        "INSERT OR REPLACE INTO character_cache (id, data) VALUES (1, ?)",
        params![serde_json::to_string(&json!({"key": key, "entry": entry}))?],
    )?;
    Ok(())
}

/// Return the resident hydrated character, hydrating once and reusing thereafter.
/// The returned (state, card, durable) are treated as read-only.
pub fn load_cached_character(
    config: &Json, conn: Option<&Connection>,
) -> Result<(Json, Json, Option<Json>)> {
    let card_path = PathBuf::from(get_s(config, "card").ok_or_else(|| LoopError::invalid("config requires card"))?);
    let log_path = get_s(config, "log").map(PathBuf::from);
    let card_mtime = std::fs::metadata(&card_path).ok().and_then(|m| m.modified().ok())
        .map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0));
    let log_mtime = log_path.as_ref().and_then(|p| {
        if p.exists() {
            std::fs::metadata(p).ok().and_then(|m| m.modified().ok())
                .map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0))
        } else {
            None
        }
    });
    let mut durable = None;
    if let Some(conn) = conn {
        ensure_durable_schema(conn)?;
        durable = load_durable(conn)?;
        if durable.is_none() {
            if let Some(log) = &log_path {
                durable = import_log_yaml(conn, log)?;
            }
        }
    }
    // Durable commits change the row without touching file mtimes, so the
    // durable revision/timestamp joins the cache key.
    let durable_stamp: Option<(Value, Value)> = conn.and_then(|conn| {
        conn.query_row(
            "SELECT json_extract(data, '$.revision'), json_extract(data, '$.updated_at') FROM durable_state WHERE id=1",
            [],
            |r| Ok((r.get::<_, Option<Value>>(0)?, r.get::<_, Option<Value>>(1)?)),
        )
        .ok()
        .map(|(a, b)| (a.unwrap_or(Value::Null), b.unwrap_or(Value::Null)))
    });
    let base_key = character_cache_key(config, card_mtime, log_mtime);
    let key = format!("{base_key}|{}", serde_json::to_string(&durable_stamp)?);
    if let Some(entry) = RESIDENT_CHARACTERS.lock().unwrap().get(&key) {
        return Ok((
            entry["state"].clone(),
            entry["card"].clone(),
            entry.get("durable").cloned(),
        ));
    }
    if let Some(conn) = conn {
        if let Some(entry) = stored_character_cache(conn, &key)? {
            RESIDENT_CHARACTERS.lock().unwrap().insert(key.clone(), entry.clone());
            return Ok((entry["state"].clone(), entry["card"].clone(), entry.get("durable").cloned()));
        }
    }
    let card = golem::load_character(&card_path, get_s(config, "slug"))?;
    if config.get("profile").and_then(b).unwrap_or(false) {
        verify_identity_core(config, &card)?;
    }
    let (mut state, durable) = if let Some(durable) = &durable {
        (golem::overlay_durable(&card, Some(durable), config.get("goal_changes"))?, Some(durable.clone()))
    } else {
        let (state, durable) = golem::overlay_log(&card, log_path.as_deref(), config.get("goal_changes"))?;
        (state, durable)
    };
    db::check_character_files(config, &card, durable.as_ref())?;
    if let Some(cid) = get_s(config, "character_id") {
        state.as_object_mut().unwrap().insert("character_id".to_string(), json!(cid));
    }
    let memory_version = json!([key.split('|').next().unwrap_or(""), log_mtime]);
    state.as_object_mut().unwrap().insert("_memory_version".to_string(), json!(serde_json::to_string(&memory_version)?));
    let entry = json!({"card": card, "state": state, "durable": durable});
    RESIDENT_CHARACTERS.lock().unwrap().insert(key.clone(), entry.clone());
    if let Some(conn) = conn {
        store_character_cache(conn, &key, &entry)?;
    }
    Ok((entry["state"].clone(), entry["card"].clone(), entry.get("durable").cloned()))
}

/// Owner fallback for legacy databases without a character id on the runtime row.
pub fn cached_identity(conn: &Connection) -> Option<String> {
    let row = conn
        .query_row("SELECT data FROM character_cache WHERE id = 1", [], |r| r.get::<_, String>(0))
        .optional().ok()??;
    let entry: Json = serde_json::from_str(&row).ok()?;
    entry
        .pointer("/entry/state/character_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Move a legacy embedded character cache out of the runtime row (one-time).
pub fn migrate_runtime_row(conn: &Connection, config: &mut Json) -> Result<()> {
    if !config.as_object().unwrap().contains_key("cached_character") {
        return Ok(());
    }
    let legacy = config.as_object_mut().unwrap().remove("cached_character").unwrap();
    ensure_character_cache_table(conn)?;
    let card_path = PathBuf::from(get_s(config, "card").unwrap_or(""));
    let log_path = get_s(config, "log").map(PathBuf::from);
    let key = character_cache_key(
        config,
        card_path.metadata().ok().and_then(|m| m.modified().ok()).map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)),
        log_path.and_then(|p| p.metadata().ok()).and_then(|m| m.modified().ok()).map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)),
    );
    let stored = json!({
        "card_mtime": legacy.get("card_mtime"),
        "log_mtime": legacy.get("log_mtime"),
        "goal_changes": legacy.get("goal_changes"),
        "card": legacy.get("card"),
        "state": legacy.get("state"),
        "durable": legacy.get("durable"),
    });
    conn.execute(
        "INSERT OR REPLACE INTO character_cache (id, data) VALUES (1, ?)",
        params![serde_json::to_string(&json!({"key": key, "entry": stored}))?],
    )?;
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
    Ok(())
}

/// Seed identity fields: immutable after creation (outside tampering only).
pub const IDENTITY_SEED_FIELDS: &[&str] = &["name", "call_name", "birthday"];

/// Evolvable identity fields: can change via the sanctioned identity-update path.
pub const IDENTITY_EVOLVABLE_FIELDS: &[&str] = &[
    "cognitive_bias", "cognitive_gift", "voice", "cultural_bias",
    "depth_of_knowledge", "history_anchors", "physical",
    "pleasure_sources", "physical_pleasure_sources", "sexual_pleasure_sources",
    "intimacy_boundaries", "co_residents",
];

fn py_json_dumps(value: &Json) -> String {
    match value {
        Json::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let items: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}: {}", serde_json::to_string(k).unwrap_or_default(), py_json_dumps(&map[k])))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        Json::Array(arr) => {
            let items: Vec<String> = arr.iter().map(py_json_dumps).collect();
            format!("[{}]", items.join(", "))
        }
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn hash_fields(card: &Json, fields: &[&str]) -> String {
    let mut core = Map::new();
    for key in fields {
        if let Some(v) = card.get(*key) {
            core.insert(key.to_string(), v.clone());
        }
    }
    let blob = py_json_dumps(&Json::Object(core));
    crate::wake::sha256_hex(blob.as_bytes())
}

/// Hash of the immutable seed fields. Never changes after creation.
pub fn identity_seed_hash(card: &Json) -> String {
    hash_fields(card, IDENTITY_SEED_FIELDS)
}

/// Hash of all identity-core fields. May be updated via the sanctioned path.
pub fn identity_core_hash(card: &Json) -> String {
    let mut all: Vec<&str> = IDENTITY_SEED_FIELDS.to_vec();
    all.extend_from_slice(IDENTITY_EVOLVABLE_FIELDS);
    hash_fields(card, &all)
}

/// Verify card integrity against stored hashes.
///
/// The seed hash must never change. The core hash may differ only if an
/// authorized identity update was recorded (see `authorize_identity_update`).
pub fn verify_identity_core(config: &Json, card: &Json) -> Result<()> {
    if let Some(stored_seed) = get_s(config, "identity_seed_hash") {
        if identity_seed_hash(card) != stored_seed {
            return Err(LoopError::invalid(
                "Character card seed identity (name, birthday) has changed. This cannot be altered through any sanctioned path.",
            ));
        }
    }
    if let Some(stored_core) = get_s(config, "identity_core_hash") {
        let current_core = identity_core_hash(card);
        if current_core != stored_core {
            let authorized = arr(config.get("identity_core_authorized_hashes").unwrap_or(&Json::Null))
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<std::collections::HashSet<_>>();
            if !authorized.contains(current_core.as_str()) {
                return Err(LoopError::invalid(
                    "Character card identity core has changed outside the sanctioned path. Use identity-update to authorize legitimate identity evolution, or restore the original card fields.",
                ));
            }
        }
    }
    Ok(())
}

/// Sanctioned path for identity evolution: record the new core hash as authorized.
pub fn authorize_identity_update(
    conn: &Connection, config: &mut Json, card: &Json, actor: &str, reason: &str,
) -> Result<Json> {
    let new_core = identity_core_hash(card);
    let new_seed = identity_seed_hash(card);
    if let Some(stored_seed) = get_s(config, "identity_seed_hash") {
        if new_seed != stored_seed {
            return Err(LoopError::invalid("Seed identity fields (name, birthday) cannot be changed."));
        }
    }
    let obj = config.as_object_mut().ok_or_else(|| LoopError::invalid("config must be an object"))?;
    let authorized = obj.entry("identity_core_authorized_hashes".to_string()).or_insert(Json::Array(vec![]));
    if let Some(a) = authorized.as_array_mut() {
        if !a.iter().any(|v| v.as_str() == Some(new_core.as_str())) {
            a.push(json!(new_core));
        }
    }
    obj.insert("identity_core_hash".to_string(), json!(new_core));
    let audit_entry = json!({
        "at": crate::py_isoformat(chrono::Utc::now()),
        "actor": actor,
        "reason": reason,
        "core_hash": new_core,
    });
    let audit = obj.entry("identity_update_audit".to_string()).or_insert(Json::Array(vec![]));
    if let Some(a) = audit.as_array_mut() {
        a.push(audit_entry.clone());
    }
    let audit_len = audit.as_array().map(|a| a.len()).unwrap_or(0);
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(config)?])?;
    Ok(json!({"authorized": true, "core_hash": new_core, "audit_entries": audit_len}))
}

/// Extract core identity and voice constraints without dumping full memories or history.
pub fn build_identity_anchor(card: &Json, state: &Json) -> Json {
    let mut anchor = Map::new();
    for key in [
        "name", "call_name", "character_id", "cognitive_bias", "cognitive_gift", "voice",
        "pleasure_sources", "physical_pleasure_sources", "co_residents",
    ] {
        if let Some(v) = card.get(key) {
            anchor.insert(key.to_string(), v.clone());
        }
    }
    // Culture and history are identity facts, like birthday: the character
    // should not have to recall them by cue, so every packet states them.
    for key in ["cultural_bias", "depth_of_knowledge", "history_anchors", "physical"] {
        if let Some(v) = card.get(key) {
            anchor.insert(key.to_string(), v.clone());
        }
    }
    // Birthday and age are identity facts, not memories: a character should
    // not have to recall them by cue, so every packet states them outright.
    if let Some(birthday) = get_s(card, "birthday").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        anchor.insert("birthday".to_string(), json!(birthday));
    }
    let state_age = state.get("age").and_then(|v| v.as_i64()).filter(|a| *a > 0);
    let age = match state_age {
        Some(a) => Some(a),
        None => {
            let a = golem::card_age(card);
            if a > 0 { Some(a) } else { None }
        }
    };
    if let Some(age) = age {
        anchor.insert("age".to_string(), json!(age));
    }
    let boundaries: Vec<String> = arr(card.get("intimacy_boundaries").unwrap_or(&Json::Null))
        .iter()
        .filter_map(|v| s(v))
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.to_string())
        .collect();
    if !boundaries.is_empty() {
        anchor.insert("intimacy_boundaries".to_string(), json!(boundaries));
    }
    if golem::canon_adult(state) {
        if let Some(v) = card.get("sexual_pleasure_sources") {
            anchor.insert("sexual_pleasure_sources".to_string(), v.clone());
        }
    }
    for key in ["active_focus", "defense_posture", "social_facade"] {
        if let Some(v) = state.get(key) {
            anchor.insert(key.to_string(), v.clone());
        }
    }
    // Secondary coping routes belong in the packet. The card's own list
    // wins; durable weights fill in when a card only carries numbers.
    if let Some(anchors) = card.get("latent_anchors").and_then(|v| v.as_array()).filter(|a| !a.is_empty()) {
        anchor.insert("latent_anchors".to_string(), json!(anchors));
    } else if let Some(weights) = state.get("latent_weights").and_then(|v| v.as_object()).filter(|o| !o.is_empty()) {
        let list: Vec<Json> = weights
            .iter()
            .map(|(key, weight)| json!({"realm": key.replace("Realm_", ""), "weight": weight}))
            .collect();
        anchor.insert("latent_anchors".to_string(), Json::Array(list));
    }
    Json::Object(anchor)
}

/// Match stored memory cues against incoming event text for on-demand recall.
pub fn extract_memory_cues(event: &Json, stimulus: &Json, memories: &Json) -> Vec<String> {
    let explicit: Vec<String> = arr(&stimulus.get("memory_cues").cloned().unwrap_or(Json::Null).or_empty())
        .iter()
        .filter_map(|c| s(c).map(|x| x.trim().to_lowercase()))
        .filter(|c| !c.is_empty())
        .collect();
    let mut seen: std::collections::HashSet<String> = explicit.iter().cloned().collect();
    let conversation = stimulus.get("conversation").cloned().unwrap_or(Json::Object(Map::new()));
    if !conversation.is_object() {
        return explicit;
    }
    let haystack = crate::projection::memory_cue_text(event, &conversation);
    if haystack.is_empty() || !memories.is_object() {
        return explicit;
    }
    let mut matched = explicit.clone();
    for bucket in ["detailed", "footnote", "dream"] {
        for entry in arr(memories.get(bucket).unwrap_or(&Json::Null)) {
            if !entry.is_object() {
                continue;
            }
            for cue in arr(entry.get("cues").unwrap_or(&Json::Null)) {
                let Some(cue_text) = s(cue).map(|c| c.trim().to_string()) else { continue };
                if cue_text.is_empty() || seen.contains(&cue_text.to_lowercase()) {
                    continue;
                }
                if cue_occurs(&cue_text.to_lowercase(), &haystack) {
                    matched.push(cue_text.clone());
                    seen.insert(cue_text.to_lowercase());
                }
            }
        }
    }
    matched
}

/// Read (and migrate) the runtime config row.
pub fn runtime_config(conn: &Connection, character_id: Option<&str>) -> Result<Json> {
    let row = conn
        .query_row("SELECT data FROM runtime WHERE id = 1", [], |r| r.get::<_, String>(0))
        .optional()?
        .ok_or_else(|| LoopError::invalid("Initialize the character database first"))?;
    let mut config: Json = serde_json::from_str(&row)?;
    migrate_runtime_row(conn, &mut config)?;
    if config.get("profile").and_then(b).unwrap_or(false) {
        let db_file: String = conn.query_row("PRAGMA database_list", [], |r| r.get::<_, String>(2))?;
        let directory = Path::new(&db_file).parent().unwrap().to_path_buf();
        if directory.file_name().and_then(|n| n.to_str()) != get_s(&config, "character_id") {
            return Err(LoopError::invalid("Profile database must stay in its character's directory"));
        }
        for (field, filename) in [("card", "character.yaml"), ("log", "character_log.yaml")] {
            let path = directory.join(filename);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let meta = std::fs::metadata(&path);
                match meta {
                    Ok(m) if m.nlink() == 1 && m.is_file() => {}
                    _ => return Err(LoopError::invalid(format!("Profile requires a private {filename} in {}", directory.display()))),
                }
            }
            config.as_object_mut().unwrap().insert(field.to_string(), json!(path.to_string_lossy()));
        }
    }
    if let Some(cid) = character_id {
        if get_s(&config, "character_id") != Some(cid) {
            if get_s(&config, "character_id").is_some() || config.get("lifecycle").is_some() {
                return Err(LoopError::invalid("Character ID does not match the selected database"));
            }
            // Adopt an existing single-character database in place.
            config.as_object_mut().unwrap().insert("character_id".to_string(), json!(cid));
            load_cached_character(&config, Some(conn))?;
            conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        }
    }
    if get_s(&config, "lifecycle") == Some("deleted") {
        db::clear_activity_and_archive(conn)?;
    } else if config.get("relationship_store_version").is_none() {
        relationships::initialize(conn, &mut config)?;
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
    }
    // C3: read paths never seed autonomy. behavior_settings appear only via
    // init (setup) or an explicit `migrate` / configure-behavior.
    if config.get("lifecycle").is_none() && config.get("identity_seed_hash").is_none() {
        if let Some(card_path) = get_s(&config, "card") {
            let path = PathBuf::from(card_path);
            if path.is_file() {
                let loaded = golem::load_character(&path, get_s(&config, "slug"))?;
                let seed = identity_seed_hash(&loaded);
                let core = identity_core_hash(&loaded);
                config.as_object_mut().unwrap().insert("identity_seed_hash".to_string(), json!(seed));
                config.as_object_mut().unwrap().insert("identity_core_hash".to_string(), json!(core));
                config.as_object_mut().unwrap().insert("identity_core_authorized_hashes".to_string(), json!([core]));
                conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
            }
        }
    } else if config.get("lifecycle").is_none()
        && config.get("identity_seed_hash").is_some()
        && config.get("profile").and_then(b).unwrap_or(false)
    {
        if let Some(card_path) = get_s(&config, "card") {
            let path = PathBuf::from(card_path);
            if path.is_file() {
                let loaded = golem::load_character(&path, get_s(&config, "slug"))?;
                verify_identity_core(&config, &loaded)?;
            }
        }
    }
    Ok(config)
}

/// Setup arguments for `setup`.
pub struct SetupArgs {
    pub card: PathBuf,
    pub log: Option<PathBuf>,
    pub slug: Option<String>,
    pub import_history: Option<PathBuf>,
    pub history_at: Option<String>,
    pub idle_seconds: u64,
    pub character_id: Option<String>,
}

/// Create a new character runtime row, events table, and indexes.
pub fn setup(conn: &Connection, args: &SetupArgs, now: DateTime<Utc>) -> Result<Json> {
    ensure_activity_schema(conn)?;
    ensure_durable_schema(conn)?;
    let card = args.card.canonicalize().map_err(|e| LoopError::Invalid(e.to_string()))?;
    let log = match &args.log {
        Some(l) => Some(l.canonicalize().map_err(|e| LoopError::Invalid(e.to_string()))?),
        None => None,
    };
    if let Some(log) = &log {
        import_log_yaml(conn, log)?;
    }
    let owner = args.character_id.clone();
    let mut slug = args.slug.clone();
    let data: Json = serde_yaml::from_str(&std::fs::read_to_string(&card)?)?;
    if owner.is_some() && slug.is_none() {
        if let Some(characters) = data.get("characters").and_then(|c| c.as_object()) {
            if !characters.is_empty() {
                slug = owner.clone();
            }
        }
    }
    let mut history = match &args.import_history {
        Some(p) => db::read_object(&p.to_string_lossy())?,
        None => Json::Object(Map::new()),
    };
    if let Some(at) = &args.history_at {
        if history.get("last_event_at").is_some() {
            return Err(LoopError::invalid("Imported history already has a timestamp"));
        }
        history.as_object_mut().unwrap().insert(
            "last_event_at".to_string(),
            json!(crate::py_isoformat(crate::parse_event_time_str(at)?)),
        );
    } else if let Some(last) = history.get("last_event_at").cloned() {
        history.as_object_mut().unwrap().insert(
            "last_event_at".to_string(),
            json!(crate::py_isoformat(crate::parse_event_time(&last)?)),
        );
    } else {
        history.as_object_mut().unwrap().insert(
            "last_event_at".to_string(),
            json!(crate::py_isoformat(now)),
        );
    }
    if args.idle_seconds < 1 {
        return Err(LoopError::invalid("--idle-seconds must be at least 1"));
    }
    let mut config = Map::new();
    config.insert("card".to_string(), json!(card.to_string_lossy()));
    config.insert("log".to_string(), json!(log.as_ref().map(|p| p.to_string_lossy().to_string())));
    config.insert("slug".to_string(), json!(slug));
    if let Some(owner) = &owner {
        config.insert("character_id".to_string(), json!(owner));
    }
    config.insert("idle_seconds".to_string(), json!(args.idle_seconds));
    config.insert("history".to_string(), history);
    config.insert(
        "idle_at".to_string(),
        json!(crate::py_timestamp(now + chrono::Duration::seconds(args.idle_seconds as i64))),
    );
    let mut config = Json::Object(config);
    crate::behavior::ensure_default(&mut config, now)?;
    let loaded_card = golem::load_character(&card, slug.as_deref())?;
    let seed = identity_seed_hash(&loaded_card);
    let core = identity_core_hash(&loaded_card);
    config.as_object_mut().unwrap().insert("identity_seed_hash".to_string(), json!(seed));
    config.as_object_mut().unwrap().insert("identity_core_hash".to_string(), json!(core));
    config.as_object_mut().unwrap().insert("identity_core_authorized_hashes".to_string(), json!([core]));
    load_cached_character(&config, Some(conn))?;
    conn.execute("CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)", [])?;
    conn.execute(
        "CREATE TABLE events (
            id TEXT PRIMARY KEY,
            due REAL NOT NULL,
            input TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'queued',
            request TEXT,
            decision TEXT
        )",
        [],
    )?;
    conn.execute("CREATE INDEX due_events ON events (status, due)", [])?;
    ensure_contact_indexes_safe(conn)?;
    conn.execute(
        "CREATE TABLE observations (event_id TEXT PRIMARY KEY, topic TEXT NOT NULL, data TEXT NOT NULL)",
        [],
    )?;
    conn.execute("CREATE INDEX observation_topics ON observations (topic)", [])?;
    relationships::initialize(conn, &mut config)?;
    conn.execute("INSERT INTO runtime VALUES (1, ?)", params![serde_json::to_string(&config)?])?;
    Ok(json!({"initialized": true}))
}

fn ensure_contact_indexes_safe(conn: &Connection) -> Result<()> {
    db::ensure_contact_indexes(conn)
}

trait OrEmptyArray {
    fn or_empty(self) -> Json;
}
impl OrEmptyArray for Json {
    fn or_empty(self) -> Json {
        if self.is_null() { Json::Array(vec![]) } else { self }
    }
}

#[allow(unused)]
fn unused(_: Option<i64>, _: Option<bool>) {
    let _ = (get_i(&Json::Null, ""), get_b(&Json::Null, ""));
    let _ = obj(&Json::Null);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_anchor_extracts_core_fields() {
        let card = json!({
            "name": "Ava", "call_name": "Av", "character_id": "ava",
            "cognitive_bias": "b", "cognitive_gift": "g",
            "voice": {"register": "warm"}, "pleasure_sources": ["tea"],
            "intimacy_boundaries": ["one", "  ", "two"],
            "sexual_pleasure_sources": ["x"],
            "cultural_bias": "harbor-island covenant frame",
            "depth_of_knowledge": {"general": "broad"},
            "history_anchors": ["ferry winter"],
            "physical": "tall, sun-browned, pencil behind the ear",
        });
        let state = json!({"canon_adult": true, "age": 20, "active_focus": "Realm X", "defense_posture": "none", "social_facade": "cool"});
        let anchor = build_identity_anchor(&card, &state);
        assert_eq!(anchor["name"], json!("Ava"));
        assert_eq!(anchor["intimacy_boundaries"], json!(["one", "two"]));
        assert_eq!(anchor["sexual_pleasure_sources"], json!(["x"]));
        assert_eq!(anchor["active_focus"], json!("Realm X"));
        assert_eq!(anchor["cultural_bias"], json!("harbor-island covenant frame"));
        assert_eq!(anchor["history_anchors"], json!(["ferry winter"]));
        assert_eq!(anchor["physical"], json!("tall, sun-browned, pencil behind the ear"));
        // Non-adult state drops sexual sources.
        let anchor2 = build_identity_anchor(&card, &json!({"canon_adult": false}));
        assert!(anchor2.get("sexual_pleasure_sources").is_none());
    }

    #[test]
    fn extract_memory_cues_matches_authored_cues() {
        let event = json!({"text": "It will rain soon"});
        let stimulus = json!({"memory_cues": ["Storm"]});
        let memories = json!({"detailed": [{"cues": ["rain", "thunder"], "summary": "s"}]});
        let cues = extract_memory_cues(&event, &stimulus, &memories);
        assert!(cues.contains(&"storm".to_string()));
        assert!(cues.contains(&"rain".to_string()));
        assert!(!cues.contains(&"thunder".to_string()));
    }
}
