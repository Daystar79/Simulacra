//! Character provisioning (port of `golem_loop.initialize_character` and
//! `initialize_profile`): create a runtime once, or publish a complete,
//! physically independent character directory in one rename.

use super::with_transaction;
use crate::cache::{load_cached_character, runtime_config, setup, SetupArgs};
use crate::db::{character_database, ensure_activity_schema};
use crate::golem::{overlay_log, selected_card};
use crate::projection::pending_request;
use crate::{Json, LoopError, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Create a new character runtime once. Existing databases are preserved.
#[allow(clippy::too_many_arguments)]
pub fn initialize_character(
    db: &Path, card: &Path, log: Option<&Path>, slug: Option<&str>, idle_seconds: u64,
    import_history: Option<&Path>, history_at: Option<&str>, owned_files: &[PathBuf], character_id: Option<&str>,
) -> Result<Json> {
    with_transaction(db, true, |conn| {
        let args = SetupArgs {
            card: card.to_path_buf(),
            log: log.map(|p| p.to_path_buf()),
            slug: slug.map(|s| s.to_string()),
            import_history: import_history.map(|p| p.to_path_buf()),
            history_at: history_at.map(|s| s.to_string()),
            idle_seconds,
            character_id: character_id.map(|s| s.to_string()),
        };
        let result = setup(conn, &args, chrono::Utc::now())?;
        if !owned_files.is_empty() {
            let mut config = runtime_config(conn, None)?;
            let db_canon = db.canonicalize().map_err(LoopError::Io)?;
            let directory = db_canon.parent().unwrap().to_path_buf();
            let mut names = std::collections::BTreeSet::new();
            for path in owned_files {
                let resolved = path
                    .canonicalize()
                    .map_err(|_| LoopError::invalid("Deletion requires individually owned character files beside the database"))?;
                let ext_ok = matches!(
                    path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
                    Some("yaml") | Some("yml") | Some("json") | Some("md")
                );
                let name_ok = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| !n.starts_with('_'))
                    .unwrap_or(false);
                if path.is_symlink()
                    || resolved.parent() != Some(directory.as_path())
                    || !resolved.is_file()
                    || !ext_ok
                    || !name_ok
                    || resolved == db_canon
                {
                    return Err(LoopError::invalid("Deletion requires individually owned character files beside the database"));
                }
                names.insert(path.file_name().unwrap().to_string_lossy().to_string());
            }
            let required: Vec<PathBuf> = [Some(card.to_path_buf()), log.map(|p| p.to_path_buf()), import_history.map(|p| p.to_path_buf())]
                .into_iter()
                .flatten()
                .collect();
            for path in &required {
                let resolved = path
                    .canonicalize()
                    .map_err(|_| LoopError::invalid("Register the character card, configured log and imported history as owned files"))?;
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                if resolved.parent() != Some(directory.as_path()) || !names.contains(&name) {
                    return Err(LoopError::invalid("Register the character card, configured log and imported history as owned files"));
                }
            }
            let card_text = std::fs::read_to_string(card)?;
            let card_data: Json = serde_yaml::from_str(&card_text)?;
            if card_data.get("characters").is_some() {
                return Err(LoopError::invalid("A shared character pack cannot be registered for deletion"));
            }
            config
                .as_object_mut()
                .unwrap()
                .insert("owned_files".to_string(), json!(names.into_iter().collect::<Vec<_>>()));
            conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        }
        Ok(result)
    })
}

/// Publish a complete, physically independent character directory in one rename.
#[allow(clippy::too_many_arguments)]
pub fn initialize_profile(
    characters_dir: &Path, character_id: &str, card: Option<&Path>, log: Option<&Path>, slug: Option<&str>,
    idle_seconds: u64, import_history: Option<&Path>, history_at: Option<&str>, from_db: Option<&Path>,
) -> Result<Json> {
    let db = character_database(characters_dir, character_id)?;
    let directory = db.parent().unwrap().to_path_buf();
    if directory.exists() && directory.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
        return Err(LoopError::invalid(format!("Character directory already contains files: {}", directory.display())));
    }
    if from_db.is_some() && (card.is_some() || log.is_some() || slug.is_some() || import_history.is_some() || history_at.is_some()) {
        return Err(LoopError::invalid("An existing database supplies its own card, log, slug and history"));
    }
    if from_db.is_none() && card.is_none() {
        return Err(LoopError::invalid("Provide a character card or an existing database"));
    }
    if let Some(parent) = directory.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Stage in a sibling temp directory, then rename into place atomically.
    let staging = directory.parent().unwrap().join(format!(".staging-{character_id}-{}", std::process::id()));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    std::fs::create_dir_all(&staging)?;
    let profile = staging.join("profile");
    std::fs::create_dir(&profile)?;
    let staged_db = profile.join(db.file_name().unwrap());
    let out = initialize_profile_inner(
        &db, &profile, &staged_db, character_id, card, log, slug, idle_seconds, import_history, history_at, from_db,
    );
    if out.is_ok() {
        std::fs::rename(&profile, &directory)?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    out?;
    Ok(json!({"initialized": true, "character_id": character_id, "database": db.to_string_lossy()}))
}

#[allow(clippy::too_many_arguments)]
fn initialize_profile_inner(
    db: &Path, profile: &Path, staged_db: &Path, character_id: &str, card: Option<&Path>, log: Option<&Path>,
    slug: Option<&str>, idle_seconds: u64, import_history: Option<&Path>, history_at: Option<&str>, from_db: Option<&Path>,
) -> Result<()> {
    let mut card = card.map(|p| p.to_path_buf());
    let mut log = log.map(|p| p.to_path_buf());
    let mut slug = slug.map(|s| s.to_string());
    if let Some(from_db) = from_db {
        let original = from_db.canonicalize().map_err(LoopError::Io)?;
        // Consistent single-file snapshot of the source database.
        let src = Connection::open_with_flags(&original, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        src.execute_batch(&format!("VACUUM INTO '{}'", staged_db.to_string_lossy().replace('\'', "''")))?;
        drop(src);
        with_transaction(staged_db, false, |conn| {
            let row = conn
                .query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0))
                .optional()?
                .ok_or_else(|| LoopError::invalid("Source database has no initialized character"))?;
            let old: Json = serde_json::from_str(&row)?;
            let foreign = conn
                .query_row(
                    "SELECT id FROM events WHERE json_extract(request,'$.tick.psychosomatic_snapshot.character_id') != ? LIMIT 1",
                    params![character_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            if foreign.is_some() {
                return Err(LoopError::invalid("Recorded tick for another character at an event"));
            }
            if old.get("lifecycle").is_some()
                || old.get("character_id").and_then(|c| c.as_str()).unwrap_or(character_id) != character_id
            {
                return Err(LoopError::invalid("Existing database is closed or belongs to another character"));
            }
            card = Some(if old.get("profile").and_then(|p| p.as_bool()).unwrap_or(false) {
                original.parent().unwrap().join("character.yaml")
            } else {
                PathBuf::from(old.get("card").and_then(|c| c.as_str()).unwrap_or(""))
            });
            log = if old.get("profile").and_then(|p| p.as_bool()).unwrap_or(false) {
                Some(original.parent().unwrap().join("character_log.yaml"))
            } else {
                old.get("log").and_then(|l| l.as_str()).map(PathBuf::from)
            };
            slug = old.get("slug").and_then(|s| s.as_str()).map(|s| s.to_string());
            Ok(())
        })?;
    }
    let card = card.ok_or_else(|| LoopError::invalid("Provide a character card or an existing database"))?;
    let source = std::fs::read_to_string(&card)?;
    let data: Json = serde_yaml::from_str(&source)?;
    let slug_or_id = if from_db.is_some() { slug.clone() } else { slug.clone().or_else(|| Some(character_id.to_string())) };
    let (mut selected, location) = selected_card(&data, slug_or_id.as_deref())?;
    if from_db.is_some() {
        let (previous_state, _) = overlay_log(&selected, log.as_deref(), None)?;
        if previous_state.get("character_id").and_then(|c| c.as_str()) != Some(character_id) {
            return Err(LoopError::invalid("Imported card and log belong to a different character"));
        }
    }
    let mut source = source;
    if !location.is_empty() {
        if selected.get("character_id").is_none() {
            selected
                .as_object_mut()
                .unwrap()
                .insert("character_id".to_string(), json!(location.last().cloned().unwrap_or_default()));
        }
        source = serde_yaml::to_string(&selected)?;
    } else if selected.get("character_id").is_none() {
        selected.as_object_mut().unwrap().insert("character_id".to_string(), json!(character_id));
        source = serde_yaml::to_string(&selected)?;
    }
    let log_text = match &log {
        Some(l) => std::fs::read_to_string(l)?,
        None => String::new(),
    };
    // Parse for validation only; like Python, the original log text is
    // written back verbatim so comments, formatting, and YAML scalars that
    // don't survive a JSON round-trip are preserved byte-identical.
    let durable: Json = if log_text.trim().is_empty() {
        Json::Object(Map::new())
    } else {
        serde_yaml::from_str(&log_text)?
    };
    if !durable.is_object() {
        return Err(LoopError::invalid("Character log must be a YAML mapping"));
    }
    let log_out = if durable.get("character_id").is_none() {
        let mut durable = durable;
        durable.as_object_mut().unwrap().insert("character_id".to_string(), json!(character_id));
        serde_yaml::to_string(&durable)?
    } else {
        log_text
    };
    let local_card = profile.join("character.yaml");
    let local_log = profile.join("character_log.yaml");
    std::fs::write(&local_card, &source)?;
    std::fs::write(&local_log, log_out)?;
    if from_db.is_none() {
        super::initialize_character(
            staged_db, &local_card, Some(&local_log), slug.as_deref(), idle_seconds, import_history, history_at, &[], Some(character_id),
        )?;
    }
    with_transaction(staged_db, false, |conn| {
        ensure_activity_schema(conn)?;
        let row = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0))?;
        let mut config: Json = serde_json::from_str(&row)?;
        config.as_object_mut().unwrap().insert("character_id".to_string(), json!(character_id));
        config.as_object_mut().unwrap().insert("slug".to_string(), Value::Null);
        config.as_object_mut().unwrap().insert("card".to_string(), json!(local_card.to_string_lossy()));
        config.as_object_mut().unwrap().insert("log".to_string(), json!(local_log.to_string_lossy()));
        load_cached_character(&config, Some(conn))?;
        if from_db.is_some() {
            if let Some(owned) = config.get("owned_files").and_then(|o| o.as_array()).cloned() {
                let original_dir = from_db.as_ref().unwrap().canonicalize().map_err(LoopError::Io)?.parent().unwrap().to_path_buf();
                let mut names = std::collections::BTreeSet::from([
                    local_card.file_name().unwrap().to_string_lossy().to_string(),
                    local_log.file_name().unwrap().to_string_lossy().to_string(),
                ]);
                let previous: std::collections::BTreeSet<String> = {
                    let mut p = std::collections::BTreeSet::from([card.file_name().unwrap().to_string_lossy().to_string()]);
                    if let Some(l) = &log {
                        p.insert(l.file_name().unwrap().to_string_lossy().to_string());
                    }
                    p
                };
                for name in owned.iter().filter_map(|n| n.as_str()) {
                    if !previous.contains(name) {
                        let src_file = original_dir.join(name);
                        if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name)
                            || src_file.is_symlink()
                            || !src_file.is_file()
                            || profile.join(name).exists()
                        {
                            return Err(LoopError::invalid(format!("Cannot copy registered character file {name:?}")));
                        }
                        std::fs::copy(&src_file, profile.join(name))?;
                        names.insert(name.to_string());
                    }
                }
                config
                    .as_object_mut()
                    .unwrap()
                    .insert("owned_files".to_string(), json!(names.into_iter().collect::<Vec<_>>()));
            }
        }
        let final_card = db.parent().unwrap().join(local_card.file_name().unwrap());
        let final_log = db.parent().unwrap().join(local_log.file_name().unwrap());
        config.as_object_mut().unwrap().insert("profile".to_string(), json!(true));
        config.as_object_mut().unwrap().insert("card".to_string(), json!(final_card.to_string_lossy()));
        config.as_object_mut().unwrap().insert("log".to_string(), json!(final_log.to_string_lossy()));
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        if from_db.is_some() {
            pending_request(conn)?; // Verify ownership of an interrupted legacy turn before publishing.
        }
        Ok(())
    })?;
    Ok(())
}
