//! Command dispatch (`execute`) and the hand-rolled CLI `main`
//! (port of `golem_loop.execute` and `golem_loop.main`).

use super::{bind_host_context, check_character_wake, get_str, maintain_character, merge_tag_json, verify_host_context, with_transaction, ContextFile};
use crate::cache::{runtime_config, setup, SetupArgs};
use crate::db::{
    self, character_database, compact_event_requests, completed_event, ensure_activity_schema, load_durable, save_durable,
};
use crate::cache;
use simulacra_memory::residue;
use crate::host_notes;
use crate::lifecycle::{advance, enqueue, operator_flags, recent_events, resolve, turn_schema};
use crate::projection::{decision_context, pending_request, prompt_cache_split};
use simulacra_memory::learning::{ensure_episode_index, learned_observations, recalculate_expectations, RECENT_LIMIT};
use simulacra_memory::golem_memory::add_memory;
use simulacra_memory::recall::{self, RECENT_MEMORY_DAYS};
use crate::{behavior, reading, Json, LoopError, Result};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Parsed CLI arguments, mirroring the Python argparse namespace.
pub struct CliArgs {
    pub command: String,
    pub character_id: Option<String>,
    pub characters_dir: Option<PathBuf>,
    pub context_file: Option<PathBuf>,
    pub card: Option<PathBuf>,
    pub from_db: Option<PathBuf>,
    pub slug: Option<String>,
    pub log: Option<PathBuf>,
    pub import_history: Option<PathBuf>,
    pub history_at: Option<String>,
    pub idle_seconds: u64,
    pub event: Option<PathBuf>,
    pub world: Option<PathBuf>,
    pub decision: Option<PathBuf>,
    pub settings: Option<PathBuf>,
    pub result: Option<PathBuf>,
    pub memory: Option<PathBuf>,
    pub entry: Option<PathBuf>,
    pub topic: Option<String>,
    pub split_cache: bool,
    pub receipt: bool,
    pub body_feedback: bool,
    pub apply: bool,
    pub once: bool,
    pub limit: i64,
    pub notes_command: Option<String>,
    pub notes_kind: String,
    pub context_guid: Option<String>,
    pub actor: String,
    pub reason: String,
    pub event_id: Option<String>,
    pub at: Option<String>,
}

impl Default for CliArgs {
    fn default() -> Self {
        CliArgs {
            command: String::new(),
            character_id: None,
            characters_dir: None,
            context_file: None,
            card: None,
            from_db: None,
            slug: None,
            log: None,
            import_history: None,
            history_at: None,
            idle_seconds: 300,
            event: None,
            world: None,
            decision: None,
            settings: None,
            result: None,
            memory: None,
            entry: None,
            topic: None,
            split_cache: false,
            receipt: false,
            body_feedback: false,
            apply: false,
            once: false,
            limit: 100,
            notes_command: None,
            notes_kind: "continuity".to_string(),
            context_guid: None,
            actor: "cli".to_string(),
            reason: String::new(),
            event_id: None,
            at: None,
        }
    }
}

fn read_object_arg(path: &Path) -> Result<Json> {
    read_packet_arg(path, false)
}

fn read_packet_arg(path: &Path, decision: bool) -> Result<Json> {
    let text = if path.to_string_lossy() == "-" {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf).map_err(LoopError::Io)?;
        buf
    } else {
        std::fs::read_to_string(path).map_err(LoopError::Io)?
    };
    let text = if decision {
        crate::decision_packet::split_packet(&text).map_err(LoopError::invalid)?.body
    } else {
        text
    };
    let value: Json = serde_json::from_str(&text)?;
    if !value.is_object() {
        return Err(LoopError::invalid(format!("{} must contain a JSON object", path.display())));
    }
    Ok(value)
}

/// Dispatch one CLI command against a database (port of `golem_loop.execute`).
pub fn execute(db: &Path, args: &CliArgs) -> Result<Json> {
    if args.command == "wake-status" {
        return check_character_wake(db, args.character_id.as_deref(), args.characters_dir.is_some());
    }
    if args.command == "maintenance" {
        return maintain_character(db, args.character_id.as_deref().unwrap_or(""));
    }
    if args.command == "integrity-check" {
        return db::integrity_check(db);
    }
    if args.command == "rebuild-state" {
        return db::rebuild_state_from_ledger(db);
    }
    let no_mirror = matches!(
        args.command.as_str(),
        "context-notes" | "configure-behavior" | "configure-reading" | "behavior-claim" | "behavior-result" | "behavior-deliveries" | "behavior-metrics" | "world-claim" | "world-result" | "world-actions" | "turn-schema"
    );
    with_transaction(db, !no_mirror, |conn| {
        let now = match &args.at {
            Some(ts) => crate::parse_event_time_str(ts)?,
            None => Utc::now(),
        };
        if args.command == "init" {
            let setup_args = SetupArgs {
                card: args.card.clone().ok_or_else(|| LoopError::invalid("init requires --card"))?,
                log: args.log.clone(),
                slug: args.slug.clone(),
                import_history: args.import_history.clone(),
                history_at: args.history_at.clone(),
                idle_seconds: args.idle_seconds,
                character_id: args.character_id.clone(),
            };
            return setup(conn, &setup_args, now);
        }
        ensure_activity_schema(conn)?;
        let mut config = runtime_config(conn, args.character_id.as_deref())?;
        if args.characters_dir.is_some()
            && !config.get("profile").and_then(|p| p.as_bool()).unwrap_or(false)
            && config.get("lifecycle").is_none()
        {
            return Err(LoopError::invalid("Use --db for this legacy runtime or import it into a new character directory"));
        }
        let mut tag = Map::new();
        if let Some(cid) = get_str(&config, "character_id") {
            tag.insert("character_id".to_string(), json!(cid));
        }
        if let Some(lifecycle) = get_str(&config, "lifecycle") {
            return Ok(json!({"status": lifecycle}));
        }
        let tag_json = Json::Object(tag.clone());
        if args.command == "bind-context" {
            let guid = args.context_guid.clone().ok_or_else(|| LoopError::invalid("bind-context requires a GUID"))?;
            let out = bind_host_context(conn, &mut config, &guid)?;
            return Ok(merge_tag_json(&tag_json, out));
        }
        verify_host_context(&config, args.context_file.as_ref().map(|p| ContextFile::Path(p.clone())).as_ref())?;
        match args.command.as_str() {
            "configure-behavior" => {
                let settings = read_object_arg(args.settings.as_ref().ok_or_else(|| LoopError::invalid("settings file required"))?)?;
                return Ok(merge_tag_json(&tag_json, behavior::configure(conn, &mut config, &settings, now)?));
            }
            "configure-reading" => {
                let settings = read_object_arg(args.settings.as_ref().ok_or_else(|| LoopError::invalid("settings file required"))?)?;
                return Ok(merge_tag_json(&tag_json, reading::configure(conn, &mut config, &settings, now)?));
            }
            "reading" => return Ok(merge_tag_json(&tag_json, json!({"shelf": reading::shelf_payload(&config)}))),
            "behavior-claim" => return Ok(json!({"delivery": behavior::claim(conn, &config, now)?})),
            "behavior-result" => {
                let result = read_object_arg(args.result.as_ref().ok_or_else(|| LoopError::invalid("result file required"))?)?;
                return behavior::acknowledge(conn, &result, now);
            }
            "behavior-deliveries" => {
                let mut stmt = conn.prepare(
                    "SELECT id, recipient, status FROM behavior_delivery WHERE status IN ('pending','in_flight','unknown') ORDER BY changed, rowid LIMIT 100",
                )?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok(json!({"id": r.get::<_, String>(0)?, "recipient": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?}))
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                return Ok(json!({"deliveries": rows}));
            }
            "behavior-metrics" => return Ok(merge_tag_json(&tag_json, behavior::metrics(conn)?)),
            "world-claim" => {
                let inventory = read_object_arg(args.world.as_ref().or(args.settings.as_ref()).ok_or_else(|| LoopError::invalid("inventory file required"))?)?;
                return Ok(merge_tag_json(&tag_json, json!({"action": crate::world::claim(conn, &mut config, &inventory, now)?})));
            }
            "world-result" => {
                let result = read_object_arg(args.result.as_ref().ok_or_else(|| LoopError::invalid("result file required"))?)?;
                return Ok(merge_tag_json(&tag_json, crate::world::acknowledge(conn, &mut config, &result, now)?));
            }
            "world-actions" => return Ok(merge_tag_json(&tag_json, json!({"actions": crate::world::outstanding(conn, &config)?}))),
            "context-notes" => {
                if !(config.get("profile").and_then(|p| p.as_bool()).unwrap_or(false) && config.get("host_context_guid").is_some()) {
                    return Err(LoopError::invalid("Scoped notes require a private profile bound to a host context"));
                }
                if args.notes_command.as_deref() == Some("append") {
                    let entry = read_object_arg(args.entry.as_ref().ok_or_else(|| LoopError::invalid("entry file required"))?)?;
                    return Ok(merge_tag_json(&tag_json, host_notes::append_note(conn, &entry, now)?));
                }
                let notes = host_notes::list_notes(conn, &args.notes_kind, args.limit)?;
                return Ok(merge_tag_json(&tag_json, json!({"notes": notes})));
            }
            "run" => {
                // Heartbeat runs accept the same trusted world inventory as
                // prepare --world, so prepared idle/due turns can carry world tools.
                let world_snapshot = match &args.world {
                    Some(path) => Some(read_object_arg(path)?),
                    None => None,
                };
                return advance(conn, &mut config, now, true, true, world_snapshot.as_ref());
            }
            "recalculate-expectations" => return Ok(recalculate_expectations(conn, &mut config)?),
            "compact-history" => return compact_event_requests(conn, args.apply),
            "migrate" => {
                let seeded = behavior::ensure_default(&mut config, now)?;
                let backfilled = behavior::ensure_default_capabilities(&mut config);
                if seeded || backfilled {
                    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
                }
                ensure_episode_index(conn)?;
                recall::ensure_memory_terms(conn)?;
                let episode_terms: i64 = conn.query_row("SELECT count(*) FROM episode_terms", [], |r| r.get(0))?;
                let memory_terms: i64 = conn.query_row("SELECT count(*) FROM memory_terms", [], |r| r.get(0))?;
                return Ok(merge_tag_json(
                    &tag_json,
                    json!({"migrate": {
                        "behavior_defaulted": seeded,
                        "behavior_capabilities_backfilled": backfilled,
                        "behavior_settings": config.get("behavior_settings"),
                        "episode_terms": episode_terms,
                        "memory_terms": memory_terms,
                        "note": "Schema, behavior tables, and recall indexes are applied on first read; this command builds them eagerly and reports the result",
                    }}),
                ));
            }
            "compress-memories" => {
                let out = recall::compress_old_memories(conn, Some(&crate::py_isoformat(now)), RECENT_MEMORY_DAYS)?;
                return Ok(merge_tag_json(&tag_json, serde_json::to_value(out)?));
            }
            "enqueue" | "prepare" => {
                if let Some(event_path) = &args.event {
                    let event = read_object_arg(event_path)?;
                    if get_str(&event, "kind") == Some("incoming") && config.get("owned_files").is_some() {
                        return Err(LoopError::invalid("Send incoming messages through the host boundary assessment"));
                    }
                    let queued = enqueue(conn, &event, &config["history"], now, None)?;
                    if args.command == "enqueue" {
                        return Ok(queued);
                    }
                    if !queued.get("queued").and_then(|q| q.as_bool()).unwrap_or(false) {
                        if let Some(receipt) = completed_event(conn, get_str(&event, "id").unwrap_or(""))? {
                            return Ok(merge_tag_json(&tag_json, receipt));
                        }
                    }
                }
            }
            _ => {}
        }
        if args.command == "prepare" {
            let world_snapshot = match &args.world {
                Some(path) => Some(read_object_arg(path)?),
                None => None,
            };
            let result = advance(conn, &mut config, now, true, true, world_snapshot.as_ref())?;
            if matches!(get_str(&result, "status"), Some("pending") | Some("waiting_for_host")) {
                let req = pending_request(conn)?.ok_or_else(|| LoopError::invalid("No pending request"))?;
                let payload = if args.split_cache { prompt_cache_split(&req) } else { decision_context(&req) };
                return Ok(json!({"status": "pending", "request": payload}));
            }
            return Ok(result);
        }
        match args.command.as_str() {
            "resolve" => {
                let decision_path = args.decision.as_ref().ok_or_else(|| LoopError::invalid("resolve requires a decision file"))?;
                let decision = read_packet_arg(decision_path, true)?;
                let result = resolve(conn, &decision, &config["history"], now)?;
                if args.receipt {
                    let mut receipt = tag_json.clone();
                    if let Some(completed) = completed_event(conn, get_str(&decision, "id").unwrap_or(""))? {
                        if let (Some(obj), Some(c)) = (receipt.as_object_mut(), completed.as_object()) {
                            for (k, v) in c {
                                obj.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    if let Some(warnings) = result.get("body_feedback_warnings") {
                        receipt.as_object_mut().unwrap().insert("body_feedback_warnings".to_string(), warnings.clone());
                    }
                    if args.body_feedback {
                        let feedback = if result.get("resolved").and_then(|r| r.as_bool()).unwrap_or(false) {
                            result.get("body_response").cloned()
                        } else {
                            let saved: Option<String> = conn
                                .query_row(
                                    "SELECT json_extract(request, '$.body_response') FROM events WHERE id=?",
                                    params![get_str(&decision, "id").unwrap_or("")],
                                    |r| r.get(0),
                                )
                                .optional()?
                                .flatten();
                            saved.map(|s| serde_json::from_str::<Json>(&s)).transpose()?
                        };
                        if let Some(fb) = feedback {
                            receipt.as_object_mut().unwrap().insert("body_response".to_string(), fb);
                        }
                    }
                    return Ok(receipt);
                }
                return Ok(result);
            }
            "pending" => return Ok(pending_request(conn)?.unwrap_or(Value::Null)),
            "turn-schema" => {
                let req = pending_request(conn)?.ok_or_else(|| LoopError::invalid("No pending request"))?;
                return Ok(merge_tag_json(&tag_json, json!({"schema": turn_schema(&req)})));
            }
            "operator-queue" => return Ok(merge_tag_json(&tag_json, crate::operator_queue::snapshot(conn, args.limit)?)),
            "operator-retry" => {
                let event_id = args.event_id.as_ref().ok_or_else(|| LoopError::invalid("operator-retry requires an event ID"))?;
                return Ok(merge_tag_json(&tag_json, crate::operator_queue::retry_event(
                    conn, event_id, &args.actor, &args.reason, Utc::now())?));
            }
            "operator-clear" => {
                return Ok(merge_tag_json(&tag_json, crate::operator_queue::clear_parked(
                    conn, args.event_id.as_deref(), &args.actor, &args.reason, Utc::now())?));
            }
            "drift-report" => {
                return Ok(merge_tag_json(&tag_json, crate::drift::drift_report(conn, &config, args.limit.max(1) as usize)?));
            }
            "rejection-summary" => {
                return Ok(merge_tag_json(&tag_json, residue::rejection_summary(conn, args.limit.max(1))?));
            }
            "reconcile-stores" => {
                return Ok(merge_tag_json(&tag_json, db::reconcile_memory_stores(conn)?));
            }
            "identity-update" => {
                let card = crate::golem::load_character(Path::new(&get_str(&config, "card").unwrap_or_default()), config.get("slug").and_then(|s| s.as_str()))?;
                let actor = if args.actor.is_empty() { "operator" } else { &args.actor };
                let reason = if args.reason.is_empty() { "unspecified" } else { &args.reason };
                return Ok(merge_tag_json(&tag_json, cache::authorize_identity_update(conn, &mut config, &card, actor, reason)?));
            }
            "timeline" => return Ok(json!(recent_events(conn, args.limit.max(1) as usize, None)?)),
            "learned" => {
                let topic = args.topic.clone().ok_or_else(|| LoopError::invalid("learned requires a topic"))?;
                return Ok(json!(learned_observations(conn, &topic, args.limit)?));
            }
            "remember" => {
                let memory = read_object_arg(args.memory.as_ref().ok_or_else(|| LoopError::invalid("remember requires a memory file"))?)?;
                let mut durable = match load_durable(conn)? {
                    Some(d) => d,
                    None => json!({"schema_version": 2, "revision": 0, "character_id": config.get("character_id"), "memories": {}}),
                };
                if let Some(cid) = get_str(&config, "character_id") {
                    let durable_cid = durable.get("character_id").and_then(|c| c.as_str());
                    if durable_cid.is_some() && durable_cid != Some(cid) {
                        return Err(LoopError::invalid("Cannot save a memory to a different character's durable state"));
                    }
                }
                let saved = add_memory(&mut durable, &memory)?;
                if saved {
                    save_durable(conn, &durable)?;
                }
                return Ok(merge_tag_json(&tag_json, json!({"memory_saved": saved})));
            }
            _ => {}
        }
        // status
        let activities: Vec<Json> = {
            let mut stmt = conn.prepare("SELECT * FROM activities ORDER BY started_at")?;
            let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
            let rows = stmt.query_map([], |r| {
                let mut obj = Map::new();
                for (i, name) in cols.iter().enumerate() {
                    let val: Value = if name == &"data" {
                        let s: String = r.get(i)?;
                        serde_json::from_str(&s).unwrap_or(Value::Null)
                    } else {
                        let s: Option<String> = r.get(i)?;
                        s.map(Value::String).unwrap_or(Value::Null)
                    };
                    obj.insert(name.to_string(), val);
                }
                Ok(Json::Object(obj))
            })?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        Ok(json!({
            "history": config["history"],
            "expectations": config.get("expectations").cloned().unwrap_or(Json::Object(Map::new())),
            "foreground_focus": config.get("foreground_focus").cloned().unwrap_or(Json::Null),
            "activities": activities,
            "pending": pending_request(conn)?,
            "operator_flags": operator_flags(conn, None)?,
            "need_deferrals": config.get("need_deferrals").cloned().unwrap_or(json!([])),
            "body_check_stats": config.get("body_check_stats").cloned().unwrap_or(Json::Object(Map::new())),
            "voice_drift_stats": config.get("voice_drift_stats").cloned().unwrap_or(Json::Object(Map::new())),
            "rejection_summary": residue::rejection_summary(conn, 20)?,
            "recent": recent_events(conn, RECENT_LIMIT, None)?,
        }))
    })
}

/// Every command `execute` dispatches. Unknown commands must fail loudly
/// rather than fall through to the status payload.
const KNOWN_COMMANDS: &[&str] = &[
    "init",
    "run",
    "prepare",
    "resolve",
    "pending",
    "turn-schema",
    "status",
    "wake-status",
    "maintenance",
    "configure-behavior",
    "configure-reading",
    "reading",
    "behavior-claim",
    "behavior-result",
    "behavior-deliveries",
    "behavior-metrics",
    "world-claim",
    "world-result",
    "world-actions",
    "bind-context",
    "context-notes",
    "enqueue",
    "timeline",
    "learned",
    "remember",
    "migrate",
    "compact-history",
    "compress-memories",
    "recalculate-expectations",
    "operator-queue",
    "operator-retry",
    "operator-clear",
    "integrity-check",
    "rebuild-state",
    "reconcile-stores",
    "drift-report",
    "rejection-summary",
    "identity-update",
];

// ---------------------------------------------------------------------------
// CLI main (hand-rolled argv parsing; no clap dependency).
// ---------------------------------------------------------------------------

/// Hand-rolled CLI entry point. Returns the process exit code.
pub fn main(argv: &[String]) -> i32 {
    match run_cli(argv) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("{msg}");
            1
        }
    }
}

fn print_compact(value: &Json) {
    println!("{}", serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()));
}

fn run_cli(argv: &[String]) -> std::result::Result<i32, String> {
    let mut args = CliArgs::default();
    let mut db: Option<PathBuf> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        macro_rules! value {
            ($flag:expr) => {{
                i += 1;
                argv.get(i).cloned().ok_or_else(|| format!("{} requires a value", $flag))?
            }};
        }
        match a {
            "--db" => db = Some(PathBuf::from(value!("--db"))),
            "--characters-dir" => args.characters_dir = Some(PathBuf::from(value!("--characters-dir"))),
            "--character-id" => args.character_id = Some(value!("--character-id")),
            "--context-file" => args.context_file = Some(PathBuf::from(value!("--context-file"))),
            "--card" => args.card = Some(PathBuf::from(value!("--card"))),
            "--from-db" => args.from_db = Some(PathBuf::from(value!("--from-db"))),
            "--slug" => args.slug = Some(value!("--slug")),
            "--log" => args.log = Some(PathBuf::from(value!("--log"))),
            "--import-history" => args.import_history = Some(PathBuf::from(value!("--import-history"))),
            "--history-at" => args.history_at = Some(value!("--history-at")),
            "--idle-seconds" => {
                args.idle_seconds = value!("--idle-seconds").parse().map_err(|_| "--idle-seconds must be an integer".to_string())?
            }
            "--event" => args.event = Some(PathBuf::from(value!("--event"))),
            "--world" => args.world = Some(PathBuf::from(value!("--world"))),
            "--decision" => args.decision = Some(PathBuf::from(value!("--decision"))),
            "--split-cache" => args.split_cache = true,
            "--receipt" => args.receipt = true,
            "--body-feedback" => args.body_feedback = true,
            "--apply" => args.apply = true,
            "--once" => args.once = true,
            "--limit" => {
                args.limit = value!("--limit").parse().map_err(|_| "--limit must be an integer".to_string())?
            }
            "--actor" => args.actor = value!("--actor"),
            "--reason" => args.reason = value!("--reason"),
            "--event-id" => args.event_id = Some(value!("--event-id")),
            "--at" => args.at = Some(value!("--at")),
            other if other.starts_with("--") => return Err(format!("unknown option: {other}")),
            other => positional.push(other.to_string()),
        }
        i += 1;
    }
    if positional.is_empty() {
        return Err("a command is required (init, run, prepare, wake-status, maintenance, status, ...)".to_string());
    }
    args.command = positional.remove(0);
    if args.command == "operator-retry" && positional.len() == 1 && args.event_id.is_none() {
        args.event_id = Some(positional.remove(0));
    }
    if !KNOWN_COMMANDS.contains(&args.command.as_str()) {
        return Err(format!(
            "unknown command: '{}' (known commands: {})",
            args.command,
            KNOWN_COMMANDS.join(", ")
        ));
    }
    match args.command.as_str() {
        "bind-context" => args.context_guid = positional.first().cloned(),
        "context-notes" => {
            if let Some(sub) = positional.first() {
                args.notes_command = Some(sub.clone());
                if sub == "append" {
                    args.entry = positional.get(1).map(PathBuf::from);
                } else if sub == "list" {
                    if let Some(v) = positional.get(1) {
                        args.notes_kind = v.clone();
                    }
                }
            }
        }
        "learned" => args.topic = positional.first().cloned(),
        "remember" => args.memory = positional.first().map(PathBuf::from),
        "enqueue" => args.event = positional.first().map(PathBuf::from),
        "resolve" => args.decision = positional.first().map(PathBuf::from),
        "configure-behavior" | "configure-reading" => args.settings = positional.first().map(PathBuf::from),
        "world-claim" => args.world = positional.first().map(PathBuf::from),
        "world-result" => args.result = positional.first().map(PathBuf::from),
        "behavior-result" => args.result = positional.first().map(PathBuf::from),
        _ => {}
    }
    if args.command == "resolve" && args.body_feedback && !args.receipt {
        return Err("--body-feedback requires --receipt".to_string());
    }
    if args.command == "timeline" && args.limit < 1 {
        return Err("--limit must be positive".to_string());
    }
    if args.command == "context-notes" && args.notes_command.as_deref() == Some("list") && !(1..=100).contains(&args.limit) {
        return Err("--limit must be between 1 and 100".to_string());
    }
    if let Some(dir) = &args.characters_dir {
        let cid = args.character_id.clone().ok_or_else(|| "--characters-dir requires --character-id".to_string())?;
        let resolved = character_database(dir, &cid).map_err(|e| e.to_string())?;
        db = Some(resolved);
        if args.command == "init" {
            let out = super::initialize_profile(
                dir,
                &cid,
                args.card.as_deref(),
                args.log.as_deref(),
                args.slug.as_deref(),
                args.idle_seconds,
                args.import_history.as_deref(),
                args.history_at.as_deref(),
                args.from_db.as_deref(),
            )
            .map_err(|e| e.to_string())?;
            print_compact(&out);
            return Ok(0);
        }
    }
    if args.command == "init" && args.from_db.is_some() {
        return Err("--from-db requires --characters-dir and --character-id".to_string());
    }
    let db = db.ok_or_else(|| "one of --db or --characters-dir is required".to_string())?;
    if args.command != "init" && !db.is_file() {
        return Err("Initialize the character database first".to_string());
    }
    if args.command != "run" || args.once {
        // Tight separators: this is the host-facing packet boundary, where
        // every byte between tokens reaches the LLM prompt verbatim.
        let out = execute(&db, &args).map_err(|e| e.to_string())?;
        print_compact(&out);
        return Ok(0);
    }
    loop {
        let result = execute(&db, &args).map_err(|e| e.to_string())?;
        if let Some(status) = result.get("status").and_then(|s| s.as_str()) {
            if ["ended", "deleting", "deleted"].contains(&status) {
                return Ok(0);
            }
            if status == "pending" || status == "failed" {
                print_compact(&result);
            } else {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        } else {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}
