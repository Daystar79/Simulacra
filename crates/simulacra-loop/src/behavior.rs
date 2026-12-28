//! Character-owned choices and host-owned execution for autonomous turns
//! (port of `golem_loop_modules/behavior.py`).

use simulacra_memory::recall::content_terms;
use simulacra_memory::residue;
use simulacra_goals::relationship_memory as relationships;
use crate::{b, get_b, get_s, i, s, Json, LoopError, Result};
use chrono::{DateTime, Timelike, Utc};
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map};
use std::collections::{BTreeMap, BTreeSet, HashSet};

lazy_static! {
    pub static ref BASE: BTreeMap<&'static str, &'static str> = [
        ("eat", "physiological"), ("drink", "physiological"), ("sleep", "physiological"),
        ("hygiene", "physiological"), ("comfort", "physiological"), ("read", "cognitive"),
        ("learn", "cognitive"), ("investigate", "cognitive"), ("reflect", "cognitive"),
        ("solve", "cognitive"), ("write", "creative"), ("draw", "creative"),
        ("compose", "creative"), ("design", "creative"), ("contact", "social"),
        ("explore", "environmental"), ("organize", "environmental"), ("clean", "environmental"),
        ("play", "recreational"), ("music", "recreational"), ("plan", "executive"),
        ("rest", "inactivity"), ("observe", "inactivity"), ("daydream", "inactivity"),
        ("inactive", "inactivity"),
    ]
    .into_iter()
    .collect();
    pub static ref INTERNAL: HashSet<&'static str> = HashSet::from(["inactive", "observe", "daydream", "reflect", "plan"]);
    pub static ref OUTCOMES: HashSet<&'static str> = HashSet::from(["sent", "blocked", "unavailable", "failed", "unknown"]);
    pub static ref CHOICES: HashSet<&'static str> =
        HashSet::from(["select", "continue", "interrupt", "refuse", "defer", "withdraw", "propose", "inactive"]);
    pub static ref REQUEST_CHOICES: HashSet<&'static str> = HashSet::from(["accept", "refuse", "defer", "withdraw"]);
}

pub const DEFAULT_INTERVAL_SECONDS: u64 = 3600;

pub fn identifier(value: &Json, label: &str) -> Result<String> {
    lazy_static! {
        static ref RE: Regex = Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.:-]{0,159}$").unwrap();
    }
    match s(value) {
        Some(v) if RE.is_match(v) => Ok(v.to_string()),
        _ => Err(LoopError::invalid(format!("{label} must be a stable identifier"))),
    }
}

pub fn short_text(value: &Json, label: &str, limit: usize) -> Result<String> {
    match s(value) {
        Some(v) if !v.trim().is_empty() && crate::char_len(v) <= limit => Ok(v.to_string()),
        _ => Err(LoopError::invalid(format!("{label} requires nonempty text up to {limit} characters"))),
    }
}

pub fn ensure_schema(db: &Connection) -> Result<()> {
    db.execute(
        "CREATE TABLE IF NOT EXISTS behavior_branches (
            id TEXT PRIMARY KEY, parent TEXT NOT NULL, description TEXT NOT NULL,
            capability TEXT, event_id TEXT NOT NULL
        )",
        [],
    )?;
    db.execute(
        "CREATE TABLE IF NOT EXISTS behavior_delivery (
            id TEXT PRIMARY KEY, event_id TEXT NOT NULL UNIQUE, recipient TEXT NOT NULL,
            message TEXT NOT NULL, status TEXT NOT NULL, changed REAL NOT NULL
        )",
        [],
    )?;
    db.execute("CREATE INDEX IF NOT EXISTS behavior_delivery_status ON behavior_delivery(status, changed)", [])?;
    db.execute("CREATE INDEX IF NOT EXISTS behavior_delivery_recipient ON behavior_delivery(recipient, status, changed)", [])?;
    db.execute(
        "CREATE TABLE IF NOT EXISTS behavior_requests (
            request_id TEXT NOT NULL, speaker TEXT NOT NULL, event_id TEXT NOT NULL,
            choice TEXT NOT NULL, PRIMARY KEY (request_id, speaker)
        )",
        [],
    )?;
    Ok(())
}

/// Seed default behavior settings for character-ID profiles that never
/// configured them. Returns true when it changed config.
pub fn ensure_default(config: &mut Json, now: DateTime<Utc>) -> Result<bool> {
    if config.get("character_id").is_some()
        && !config.as_object().unwrap().contains_key("behavior_settings")
        && !config.get("behavior_opt_out").and_then(b).unwrap_or(false)
    {
        let capabilities: Vec<String> = BASE.keys().filter(|k| **k != "contact").map(|k| k.to_string()).collect();
        config.as_object_mut().unwrap().insert(
            "behavior_settings".to_string(),
            json!({"interval_seconds": DEFAULT_INTERVAL_SECONDS, "capabilities": capabilities, "contacts": {}}),
        );
        config.as_object_mut().unwrap().insert(
            "behavior_due_at".to_string(),
            json!(crate::py_timestamp(now) + DEFAULT_INTERVAL_SECONDS as f64),
        );
        return Ok(true);
    }
    Ok(false)
}

/// Backfill the pre-fix empty capability list on existing behavior configs.
pub fn ensure_default_capabilities(config: &mut Json) -> bool {
    let Some(settings) = config.get_mut("behavior_settings").and_then(|v| v.as_object_mut()) else {
        return false;
    };
    let empty_caps = settings.get("capabilities").and_then(|c| c.as_array()).map(|a| a.is_empty()).unwrap_or(false);
    let empty_contacts = settings.get("contacts").and_then(|c| c.as_object()).map(|o| o.is_empty()).unwrap_or(false);
    if empty_caps && empty_contacts {
        let capabilities: Vec<String> = BASE.keys().filter(|k| **k != "contact").map(|k| k.to_string()).collect();
        settings.insert("capabilities".to_string(), json!(capabilities));
        return true;
    }
    false
}

/// Configure the timer and host-authorized behavior capabilities.
pub fn configure(db: &Connection, config: &mut Json, settings: &Json, now: DateTime<Utc>) -> Result<Json> {
    if config.get("character_id").is_none() {
        return Err(LoopError::invalid("Behavior configuration requires a stable character ID"));
    }
    let settings_obj = settings.as_object().cloned().unwrap_or_default();
    let unknown: Vec<&String> = settings_obj
        .keys()
        .filter(|k| !["interval_seconds", "capabilities", "contacts", "enabled"].contains(&k.as_str()))
        .collect();
    if !unknown.is_empty() {
        return Err(LoopError::invalid("Unknown behavior configuration field"));
    }
    if let Some(enabled) = settings.get("enabled") {
        if b(enabled).is_none() {
            return Err(LoopError::invalid("enabled must be a boolean"));
        }
    }
    if get_b(settings, "enabled") == Some(false) {
        let cfg = config.as_object_mut().unwrap();
        cfg.remove("behavior_settings");
        cfg.remove("behavior_due_at");
        cfg.insert("behavior_opt_out".to_string(), json!(true));
        db.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
        return Ok(json!({"status": "disabled"}));
    }
    config.as_object_mut().unwrap().remove("behavior_opt_out");
    let interval = match settings.get("interval_seconds") {
        Some(v) => match i(v) {
            Some(n) if (1..=86400).contains(&n) => n,
            _ => return Err(LoopError::invalid("interval_seconds must be from 1 to 86400")),
        },
        None => 3600,
    };
    let capabilities = match settings.get("capabilities") {
        Some(v) => match v.as_array() {
            Some(list) => {
                for key in list {
                    match s(key) {
                        Some(k) if BASE.contains_key(k) && k != "contact" => {}
                        _ => return Err(LoopError::invalid("capabilities must be a list of supported simulated behaviors")),
                    }
                }
                list.iter().filter_map(|k| s(k).map(|x| x.to_string())).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
            }
            None => return Err(LoopError::invalid("capabilities must be a list of supported simulated behaviors")),
        },
        None => vec![],
    };
    let contacts = match settings.get("contacts") {
        Some(v) => match v.as_object() {
            Some(c) => c.clone(),
            None => return Err(LoopError::invalid("contacts must map authorized recipients to delivery settings")),
        },
        None => Map::new(),
    };
    for (recipient, policy) in &contacts {
        identifier(&json!(recipient), "Recipient")?;
        let policy_obj = policy.as_object().ok_or_else(|| LoopError::invalid("Contact settings require a channel and may set quiet hours and a delivery interval"))?;
        if policy_obj.keys().any(|k| !["channel", "quiet_utc", "min_interval_seconds"].contains(&k.as_str())) {
            return Err(LoopError::invalid("Contact settings require a channel and may set quiet hours and a delivery interval"));
        }
        identifier(policy.get("channel").unwrap_or(&Json::Null), "Channel")?;
        let quiet = policy.get("quiet_utc").cloned().unwrap_or(Json::Array(vec![]));
        let quiet_list = quiet.as_array().cloned().unwrap_or_default();
        let quiet_ok = quiet_list.len() == 0
            || (quiet_list.len() == 2
                && quiet_list.iter().all(|h| matches!(i(h), Some(n) if (0..24).contains(&n)))
                && !(quiet_list.len() == 2 && quiet_list[0] == quiet_list[1]));
        if !quiet_ok {
            return Err(LoopError::invalid("quiet_utc must be two different UTC hours or an empty list"));
        }
        let interval_limit = match policy.get("min_interval_seconds") {
            Some(v) => match i(v) {
                Some(n) if (1..=86400).contains(&n) => n,
                _ => return Err(LoopError::invalid("min_interval_seconds must be from 1 to 86400")),
            },
            None => 3600,
        };
        let _ = interval_limit;
    }
    config.as_object_mut().unwrap().insert(
        "behavior_settings".to_string(),
        json!({"interval_seconds": interval, "capabilities": capabilities, "contacts": contacts}),
    );
    config.as_object_mut().unwrap().insert(
        "behavior_due_at".to_string(),
        json!(crate::py_timestamp(now) + interval as f64),
    );
    db.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
    Ok(json!({"status": "configured"}))
}

/// Delivery policy for one recipient: (status, channel).
pub fn delivery_policy(
    db: &Connection, settings: &Json, recipient: &str, now: DateTime<Utc>, check_pending: bool,
) -> (String, Option<String>) {
    let contacts = settings.get("contacts").and_then(|c| c.as_object()).cloned().unwrap_or_default();
    let Some(contact) = contacts.get(recipient) else {
        return ("unavailable".to_string(), None);
    };
    if let Some(quiet) = contact.get("quiet_utc").and_then(|q| q.as_array()) {
        if quiet.len() == 2 {
            let start = quiet[0].as_i64().unwrap_or(0);
            let end = quiet[1].as_i64().unwrap_or(0);
            let hour = now.hour() as i64;
            let quiet_now = if start < end {
                start <= hour && hour < end
            } else {
                hour >= start || hour < end
            };
            if quiet_now {
                return ("blocked".to_string(), None);
            }
        }
    }
    let min_interval = contact.get("min_interval_seconds").and_then(|v| v.as_i64()).unwrap_or(3600);
    let recent = db
        .query_row(
            "SELECT 1 FROM behavior_delivery WHERE recipient=? AND (status IN ('in_flight','unknown') OR (? AND status='pending') OR (status='sent' AND changed>?)) LIMIT 1",
            params![recipient, check_pending, crate::py_timestamp(now) - min_interval as f64],
            |r| r.get::<_, i64>(0),
        )
        .is_ok();
    if recent {
        ("blocked".to_string(), None)
    } else {
        ("pending".to_string(), contact.get("channel").and_then(s).map(|c| c.to_string()))
    }
}

/// The behavior context packet for one turn.
#[allow(clippy::too_many_arguments)]
pub fn context(
    db: &Connection, config: &Json, event: &Json, body: &Json, activity: Option<&Json>, speaker: Option<&str>,
    now: DateTime<Utc>, cues: &str, baselines: Option<&Json>,
) -> Result<Json> {
    let settings = &config["behavior_settings"];
    let mut available: HashSet<String> = INTERNAL.iter().map(|s| s.to_string()).collect();
    if let Some(caps) = settings.get("capabilities").and_then(|c| c.as_array()) {
        for c in caps {
            if let Some(cs) = s(c) {
                available.insert(cs.to_string());
            }
        }
    }
    let contacts_settings = settings.get("contacts").and_then(|c| c.as_object()).cloned().unwrap_or_default();
    let mut contacts = Vec::new();
    for recipient in contacts_settings.keys() {
        let (status, _) = delivery_policy(db, settings, recipient, now, true);
        contacts.push(json!({"id": recipient, "available": status == "pending"}));
    }
    if contacts.iter().any(|c| c["available"].as_bool().unwrap_or(false)) {
        available.insert("contact".to_string());
    }
    if activity.is_some() {
        for k in ["eat", "sleep", "rest"] {
            available.remove(k);
        }
    }
    if get_s(body, "activity") == Some("sleeping") {
        available.retain(|k| k == "inactive");
        for c in &mut contacts {
            c.as_object_mut().unwrap().insert("available".to_string(), json!(false));
        }
    }
    let terms = content_terms(cues);
    let mut rows = db.prepare("SELECT * FROM behavior_branches ORDER BY rowid DESC")?;
    let mut acquired: Vec<(String, String, Option<String>, String, String)> = rows
        .query_map([], |r| {
            Ok((
                r.get::<_, String>("id")?,
                r.get::<_, String>("parent")?,
                r.get::<_, Option<String>>("capability")?,
                r.get::<_, String>("description")?,
                r.get::<_, String>("event_id")?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    acquired.sort_by(|a, b| {
        let a_overlap = terms.intersection(&content_terms(&a.3)).count();
        let b_overlap = terms.intersection(&content_terms(&b.3)).count();
        b_overlap.cmp(&a_overlap)
    });
    acquired.truncate(32);
    let mut result = Map::new();
    let possibilities: Vec<Json> = BASE
        .iter()
        .map(|(key, discipline)| json!({"id": key, "discipline": discipline, "available": available.contains(*key)}))
        .collect();
    result.insert("possibilities".to_string(), json!(possibilities));
    let acquired_json: Vec<Json> = acquired
        .iter()
        .map(|(id, parent, capability, description, event_id)| {
            json!({
                "id": id, "parent": parent, "description": description,
                "capability": capability, "event_id": event_id,
                "available": capability.as_deref().map(|c| available.contains(c)).unwrap_or(false),
            })
        })
        .collect();
    result.insert("acquired".to_string(), json!(acquired_json));
    result.insert("contacts".to_string(), json!(contacts));
    let mut rows = db.prepare(
        "SELECT id, event_id, recipient, status FROM behavior_delivery ORDER BY changed DESC, rowid DESC LIMIT 8",
    )?;
    let recent_delivery: Vec<Json> = rows
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "event_id": r.get::<_, String>(1)?,
                "recipient": r.get::<_, String>(2)?,
                "status": r.get::<_, String>(3)?,
            }))
        })?
        .collect::<std::result::Result<_, _>>()?;
    result.insert("recent_delivery".to_string(), json!(recent_delivery));
    let key = get_s(event, "request_id");
    if let (Some(key), Some(speaker)) = (key, speaker) {
        if let Ok(previous) = db.query_row(
            "SELECT event_id, choice FROM behavior_requests WHERE request_id=? AND speaker=?",
            params![key, speaker],
            |r| Ok(json!({"event_id": r.get::<_, String>(0)?, "choice": r.get::<_, String>(1)?})),
        ) {
            result.insert("previous_judgment".to_string(), previous);
        }
    }
    let mut relational = Map::new();
    let mut targets: Vec<String> = Vec::new();
    if let Some(sp) = speaker {
        if !sp.is_empty() {
            targets.push(sp.to_string());
        }
    }
    targets.extend(contacts_settings.keys().cloned());
    let mut seen = HashSet::new();
    targets.retain(|t| seen.insert(t.clone()));
    for target in targets {
        let entry = relationships::state_at(db, &target, Some(&crate::py_isoformat(now)), baselines.unwrap_or(&Json::Object(Map::new())))?;
        let values = entry.get("values").cloned().unwrap_or(Json::Object(Map::new()));
        let mut rounded = Map::new();
        if let Some(values_obj) = values.as_object() {
            for (name, value) in values_obj {
                let v = match value.as_f64() {
                    Some(f) => json!((f * 100.0).round() / 100.0),
                    None => value.clone(),
                };
                rounded.insert(name.clone(), v);
            }
        }
        relational.insert(target, Json::Object(rounded));
    }
    if !relational.is_empty() {
        result.insert("relational_context".to_string(), Json::Object(relational));
    }
    Ok(Json::Object(result))
}

/// Validate a behavior decision against the request; None when absent.
pub fn validate_choice(decision: &Json, request: &Json) -> Result<Option<Json>> {
    let Some(choice) = decision.get("behavior") else { return Ok(None) };
    if request.get("behavior_context").is_none() {
        return Err(LoopError::invalid("Configure behavioral evaluation before sending a behavior decision"));
    }
    let choice_obj = choice.as_object().cloned().unwrap_or_default();
    let allowed = ["choice", "branch", "reason", "discovery", "recipient", "message", "delivery_id", "request_choice", "tool_call", "opportunity", "expectation"];
    if choice_obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(LoopError::invalid("Invalid behavior decision fields"));
    }
    let Some(choice_name) = get_s(choice, "choice") else {
        return Err(LoopError::invalid("Unknown behavior choice"));
    };
    if !CHOICES.contains(choice_name) {
        return Err(LoopError::invalid("Unknown behavior choice"));
    }
    if let Some(reason) = choice.get("reason") {
        short_text(reason, "Behavior reason", 500)?;
    }
    if let Some(rc) = choice.get("request_choice") {
        match get_s(choice, "request_choice") {
            Some(rc) if REQUEST_CHOICES.contains(rc) && request.pointer("/event/request_id").is_some() => {}
            _ => {
                return Err(LoopError::invalid(
                    "A request judgment requires a trusted request ID and accept, refuse, defer, or withdraw",
                ))
            }
        }
        let _ = rc;
    }
    if choice_name == "select" || choice.get("branch").is_some() {
        identifier(choice.get("branch").unwrap_or(&Json::Null), "Behavior branch")?;
    }
    if choice.get("message").is_some() || choice.get("recipient").is_some() {
        if choice_name != "select" || get_s(choice, "branch") != Some("contact") || decision.get("reply").is_some() {
            return Err(LoopError::invalid("An outbound contact uses behavior.message and no ordinary reply"));
        }
        short_text(choice.get("message").unwrap_or(&Json::Null), "Contact message", 4000)?;
        identifier(choice.get("recipient").unwrap_or(&Json::Null), "Contact recipient")?;
    }
    if choice_name == "select" && get_s(choice, "branch") == Some("contact") && choice.get("message").is_none() {
        return Err(LoopError::invalid("An outbound contact requires a recipient and message"));
    }
    if let Some(delivery_id) = choice.get("delivery_id") {
        if choice_name != "withdraw" {
            return Err(LoopError::invalid("Only withdrawal may include a delivery ID"));
        }
        short_text(delivery_id, "Delivery ID", 400)?;
    }
    Ok(Some(choice.clone()))
}

/// Record an acquired branch proposal; returns its id.
pub fn acquire(db: &Connection, proposal: &Json, event_id: &str) -> Result<String> {
    let proposal_obj = proposal.as_object().cloned().unwrap_or_default();
    if proposal_obj.keys().any(|k| !["id", "parent", "description", "capability"].contains(&k.as_str())) {
        return Err(LoopError::invalid("A discovery requires an ID, parent discipline or branch, description, and optional capability"));
    }
    let key = identifier(proposal.get("id").unwrap_or(&Json::Null), "Acquired branch")?;
    let parent = identifier(proposal.get("parent").unwrap_or(&Json::Null), "Branch parent")?;
    let description = short_text(proposal.get("description").unwrap_or(&Json::Null), "Branch description", 500)?;
    let capability = match proposal.get("capability") {
        Some(v) if v.is_null() => None,
        Some(v) => match s(v) {
            Some(c) if BASE.contains_key(c) && c != "contact" => Some(c.to_string()),
            _ => return Err(LoopError::invalid("Branch capability must be an existing simulated capability")),
        },
        None => None,
    };
    if BASE.contains_key(key.as_str()) || BASE.values().any(|d| *d == key) {
        return Err(LoopError::invalid("An acquired branch cannot replace a base behavior or discipline"));
    }
    let parent_exists = BASE.contains_key(parent.as_str())
        || BASE.values().any(|d| *d == parent)
        || db.query_row("SELECT 1 FROM behavior_branches WHERE id=?", params![parent], |r| r.get::<_, i64>(0)).is_ok();
    if !parent_exists {
        return Err(LoopError::invalid("Branch parent must already exist"));
    }
    if let Some(existing) = db
        .query_row(
            "SELECT parent, description, capability FROM behavior_branches WHERE id=?",
            params![&key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
        )
        .optional()?
    {
        if existing == (parent.clone(), description.clone(), capability.clone()) {
            return Ok(key);
        }
        return Err(LoopError::invalid("The acquired branch ID is already used"));
    }
    let equivalent = db
        .query_row(
            "SELECT id FROM behavior_branches WHERE parent=? AND capability IS ? AND lower(trim(description))=lower(trim(?)) ORDER BY rowid LIMIT 1",
            params![&parent, &capability, &description],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    if let Some(eq) = equivalent {
        return Ok(eq);
    }
    db.execute(
        "INSERT INTO behavior_branches VALUES (?, ?, ?, ?, ?)",
        params![&key, &parent, &description, &capability, event_id],
    )?;
    Ok(key)
}

/// Record a choice; returns the execution availability without mutating it.
pub fn record_choice(
    db: &Connection, config: &Json, request: &Json, choice: &Json, speaker: Option<&str>, now: DateTime<Utc>,
) -> Result<Json> {
    let event = &request["event"];
    let key = get_s(event, "request_id");
    let mut judgment = get_s(choice, "request_choice").map(|s| s.to_string());
    let choice_name = get_s(choice, "choice").unwrap_or("");
    if judgment.is_none() && ["refuse", "defer", "withdraw"].contains(&choice_name) {
        judgment = Some(choice_name.to_string());
    }
    if let (Some(key), Some(speaker), Some(judgment)) = (key, speaker, &judgment) {
        db.execute(
            "INSERT INTO behavior_requests VALUES (?, ?, ?, ?) ON CONFLICT(request_id, speaker) DO UPDATE SET event_id=excluded.event_id, choice=excluded.choice",
            params![key, speaker, get_s(event, "id").unwrap_or(""), judgment],
        )?;
    }
    let mut result = Map::new();
    if let Some(discovery) = choice.get("discovery") {
        let branch = acquire(db, discovery, get_s(event, "id").unwrap_or(""))?;
        result.insert("acquired_branch".to_string(), json!(branch));
    }
    if let Some(_delivery_id) = choice.get("delivery_id") {
        let updated = db.execute(
            "UPDATE behavior_delivery SET status='withdrawn', changed=? WHERE id=? AND status='pending'",
            params![crate::py_timestamp(now), get_s(choice, "delivery_id").unwrap_or("")],
        )?;
        result.insert("status".to_string(), json!(if updated > 0 { "withdrawn" } else { "unavailable" }));
        return Ok(Json::Object(result));
    }
    if choice_name != "select" {
        result.insert("status".to_string(), json!(choice_name));
        return Ok(Json::Object(result));
    }
    let branch = get_s(choice, "branch").unwrap_or("");
    if branch == "contact" {
        let recipient = get_s(choice, "recipient").unwrap_or("");
        let settings = &config["behavior_settings"];
        let (mut status, _) = delivery_policy(db, settings, recipient, now, true);
        if request.pointer("/tick/next_history/activity").and_then(|v| v.as_str()) == Some("sleeping") {
            status = "blocked".to_string();
        }
        let delivery_id = format!("{}:{}", get_s(config, "character_id").unwrap_or(""), get_s(event, "id").unwrap_or(""));
        db.execute(
            "INSERT INTO behavior_delivery VALUES (?, ?, ?, ?, ?, ?)",
            params![&delivery_id, get_s(event, "id").unwrap_or(""), recipient, get_s(choice, "message").unwrap_or(""), &status, crate::py_timestamp(now)],
        )?;
        result.insert("status".to_string(), json!(status));
        result.insert("delivery_id".to_string(), json!(delivery_id));
        return Ok(Json::Object(result));
    }
    let options = &request["behavior_context"];
    let mut possible = None;
    if let Some(possibilities) = options.get("possibilities").and_then(|p| p.as_array()) {
        possible = possibilities.iter().find(|item| get_s(item, "id") == Some(branch)).cloned();
    }
    if possible.is_none() {
        if let Some(acquired) = options.get("acquired").and_then(|p| p.as_array()) {
            possible = acquired.iter().find(|item| get_s(item, "id") == Some(branch)).cloned();
        }
    }
    let status = match &possible {
        Some(p) if get_b(p, "available") == Some(true) => "selected",
        _ => "unavailable",
    };
    result.insert("status".to_string(), json!(status));
    Ok(Json::Object(result))
}

/// Claim one authorized outbound message for the host to deliver.
pub fn claim(db: &Connection, config: &Json, now: DateTime<Utc>) -> Result<Option<Json>> {
    let Some(settings) = config.get("behavior_settings") else {
        return Err(LoopError::invalid("Configure behavioral evaluation before claiming delivery"));
    };
    let mut rows = db.prepare("SELECT * FROM behavior_delivery WHERE status='pending' ORDER BY changed, rowid")?;
    let collected: Vec<(String, String, String, String)> = rows
        .query_map([], |r| {
            Ok((
                r.get::<_, String>("id")?,
                r.get::<_, String>("event_id")?,
                r.get::<_, String>("recipient")?,
                r.get::<_, String>("message")?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    for (id, event_id, recipient, message) in collected {
        let (status, channel) = delivery_policy(db, settings, &recipient, now, false);
        if status != "pending" {
            update_delivery(db, &id, &event_id, &status, now)?;
            continue;
        }
        update_delivery(db, &id, &event_id, "in_flight", now)?;
        return Ok(Some(json!({"id": id, "channel": channel, "recipient": recipient, "message": message})));
    }
    Ok(None)
}

fn update_delivery(db: &Connection, id: &str, event_id: &str, status: &str, now: DateTime<Utc>) -> Result<()> {
    db.execute(
        "UPDATE behavior_delivery SET status=?, changed=? WHERE id=?",
        params![status, crate::py_timestamp(now), id],
    )?;
    db.execute(
        "UPDATE events SET request=json_set(request, '$.behavior_resolution.delivery_status', ?, '$.behavior_resolution.delivery_at', ?) WHERE id=?",
        params![status, crate::py_isoformat(now), event_id],
    )?;
    Ok(())
}

/// Record the actual result of an outbound delivery.
pub fn acknowledge(db: &Connection, confirmation: &Json, now: DateTime<Utc>) -> Result<Json> {
    let delivery_id = confirmation.get("id").cloned();
    let status = confirmation.get("status").cloned();
    let keys_ok = confirmation.as_object().map(|o| {
        let mut ks: Vec<&String> = o.keys().collect();
        ks.sort();
        ks == ["id", "status"]
    }).unwrap_or(false);
    let (Some(delivery_id), Some(status)) = (delivery_id, status) else {
        return Err(LoopError::invalid("Delivery result requires an ID and a status of sent, blocked, unavailable, failed, or unknown"));
    };
    if !keys_ok || !matches!(s(&delivery_id), Some(_)) || !matches!(s(&status), Some(st) if OUTCOMES.contains(st)) {
        return Err(LoopError::invalid("Delivery result requires an ID and a status of sent, blocked, unavailable, failed, or unknown"));
    }
    let row = db
        .query_row(
            "SELECT id, event_id, status FROM behavior_delivery WHERE id=?",
            params![s(&delivery_id).unwrap()],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
        )
        .optional()?;
    let Some((id, event_id, current)) = row else {
        return Err(LoopError::invalid("Delivery must be claimed before recording its result"));
    };
    let status_str = s(&status).unwrap();
    if ![status_str, "in_flight", "unknown"].contains(&current.as_str()) {
        return Err(LoopError::invalid("Delivery must be claimed before recording its result"));
    }
    if current != status_str {
        update_delivery(db, &id, &event_id, status_str, now)?;
    }
    Ok(json!({"id": delivery_id, "status": status}))
}

/// Private counts and model time for autonomous turns.
pub fn metrics(db: &Connection) -> Result<Json> {
    let counts = db.query_row(
        "SELECT count(*) AS timer_evaluations,
            count(CASE WHEN status='resolved' THEN 1 END) AS resolved_evaluations,
            count(CASE WHEN status='resolved' AND json_extract(decision,'$.behavior.choice')='inactive'
                THEN 1 END) AS inactive_evaluations,
            count(CASE WHEN json_extract(request,'$.behavior_resolution.status') IN ('completed','ongoing')
                OR json_extract(request,'$.behavior_resolution.delivery_status')='sent'
                THEN 1 END) AS applied_actions,
            coalesce(sum(json_extract(request, '$.behavior_model_ms')), 0) AS model_ms
            FROM events WHERE json_extract(input, '$.trigger')='behavior_timer'",
        [],
        |r| {
            Ok(json!({
                "timer_evaluations": r.get::<_, i64>(0)?,
                "resolved_evaluations": r.get::<_, i64>(1)?,
                "inactive_evaluations": r.get::<_, i64>(2)?,
                "applied_actions": r.get::<_, i64>(3)?,
                "model_ms": r.get::<_, f64>(4)?,
            }))
        },
    )?;
    let acquired_branches: i64 = db.query_row("SELECT count(*) FROM behavior_branches", [], |r| r.get(0))?;
    let mut rows = db.prepare("SELECT status, count(*) FROM behavior_delivery GROUP BY status")?;
    let mut delivery_statuses = Map::new();
    for (status, count) in rows.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()? {
        delivery_statuses.insert(status, json!(count));
    }
    let mut out = counts.as_object().cloned().unwrap();
    out.insert("acquired_branches".to_string(), json!(acquired_branches));
    out.insert("delivery_statuses".to_string(), Json::Object(delivery_statuses));

    // Extended metrics (port of Python behavior.metrics): rejections by gate,
    // silent vs failed evaluations, and opportunities offered. Counts only.
    residue::ensure_schema(db)?;
    let mut rej_rows = db.prepare("SELECT gate, count(*) FROM rejection_log GROUP BY gate")?;
    let mut rejections_by_gate = Map::new();
    for (gate, count) in rej_rows
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?
    {
        rejections_by_gate.insert(gate, json!(count));
    }
    out.insert("rejections_by_gate".to_string(), Json::Object(rejections_by_gate));

    let silent_evaluations: i64 = db
        .query_row(
            "SELECT count(*) FROM events
                WHERE json_extract(input, '$.trigger')='behavior_timer' AND status='resolved'
                  AND json_extract(decision,'$.behavior.choice')='inactive'
                  AND json_extract(decision,'$.presentation.says') IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    out.insert("silent_evaluations".to_string(), json!(silent_evaluations));

    let failed_evaluations: i64 = db
        .query_row(
            "SELECT count(*) FROM events
                WHERE json_extract(input, '$.trigger')='behavior_timer' AND status<>'resolved'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    out.insert("failed_evaluations".to_string(), json!(failed_evaluations));

    let opportunities_offered: i64 = db
        .query_row(
            "SELECT coalesce(sum(
                json_array_length(json_extract(request, '$.behavior_context.opportunities'))), 0)
                FROM events WHERE json_extract(input, '$.trigger')='behavior_timer'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    out.insert("opportunities_offered".to_string(), json!(opportunities_offered));

    Ok(Json::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn identifier_and_short_text() {
        assert_eq!(identifier(&json!("abc:1_2"), "X").unwrap(), "abc:1_2");
        assert!(identifier(&json!("-bad"), "X").is_err());
        assert!(identifier(&json!(5), "X").is_err());
        assert!(short_text(&json!("hi"), "N", 5).is_ok());
        assert!(short_text(&json!("toolong!!"), "N", 5).is_err());
        assert!(short_text(&json!("  "), "N", 5).is_err());
    }

    #[test]
    fn defaults_seed_only_for_character_ids() {
        let mut config = json!({"character_id": "ava"});
        assert!(ensure_default(&mut config, Utc::now()).unwrap());
        assert!(config["behavior_settings"]["capabilities"].as_array().unwrap().len() > 10);
        assert!(!config["behavior_settings"]["capabilities"].as_array().unwrap().contains(&json!("contact")));
        let mut legacy = json!({"character_id": "ava", "behavior_settings": {"capabilities": [], "contacts": {}}});
        assert!(ensure_default_capabilities(&mut legacy));
        assert!(!legacy["behavior_settings"]["capabilities"].as_array().unwrap().is_empty());
        let mut no_id = json!({});
        assert!(!ensure_default(&mut no_id, Utc::now()).unwrap());
    }

    #[test]
    fn validate_choice_rules() {
        let request = json!({"behavior_context": {}, "event": {"id": "e1", "request_id": "r1"}});
        assert!(validate_choice(&json!({"behavior": {"choice": "select", "branch": "read"}}), &request).unwrap().is_some());
        assert!(validate_choice(&json!({}), &request).unwrap().is_none());
        assert!(validate_choice(&json!({"behavior": {"choice": "bogus"}}), &request).is_err());
        // contact requires recipient+message and no reply
        assert!(validate_choice(&json!({"behavior": {"choice": "select", "branch": "contact"}}), &request).is_err());
        assert!(validate_choice(
            &json!({"reply": "hi", "behavior": {"choice": "select", "branch": "contact", "recipient": "bob", "message": "yo"}}),
            &request,
        ).is_err());
        // request_choice requires trusted request id
        assert!(validate_choice(&json!({"behavior": {"choice": "inactive", "request_choice": "accept"}}), &request).is_ok());
        let no_req = json!({"behavior_context": {}, "event": {"id": "e1"}});
        assert!(validate_choice(&json!({"behavior": {"choice": "inactive", "request_choice": "accept"}}), &no_req).is_err());
    }

    #[test]
    fn metrics_counts_only_explicit_inactive_as_inactive() {
        let db = Connection::open_in_memory().unwrap();
        ensure_schema(&db).unwrap();
        db.execute(
            "CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT)",
            [],
        )
        .unwrap();
        let timer = json!({"trigger": "behavior_timer", "kind": "idle"});
        let insert = |id: &str, status: &str, decision: serde_json::Value, request: serde_json::Value| {
            db.execute(
                "INSERT INTO events (id, due, input, status, request, decision) VALUES (?, 0, ?, ?, ?, ?)",
                rusqlite::params![
                    id,
                    serde_json::to_string(&timer).unwrap(),
                    status,
                    serde_json::to_string(&request).unwrap(),
                    serde_json::to_string(&decision).unwrap(),
                ],
            )
            .unwrap();
        };
        // Explicit inactive choice counts.
        insert("t1", "resolved", json!({"id": "t1", "body_check": {}, "behavior": {"choice": "inactive"}}), json!({}));
        // A bare body-check decision no longer counts as inactive.
        insert("t2", "resolved", json!({"id": "t2", "body_check": {}}), json!({}));
        // An applied action counts separately.
        insert("t3", "resolved", json!({"id": "t3", "behavior": {"choice": "select", "branch": "read"}}), json!({"behavior_resolution": {"status": "completed"}}));
        let m = metrics(&db).unwrap();
        assert_eq!(m["timer_evaluations"], json!(3));
        assert_eq!(m["resolved_evaluations"], json!(3));
        assert_eq!(m["inactive_evaluations"], json!(1), "only the explicit inactive choice counts: {m}");
        assert_eq!(m["applied_actions"], json!(1));
    }

    #[test]
    fn acquire_and_record_choice_flow() {
        let db = Connection::open_in_memory().unwrap();
        ensure_schema(&db).unwrap();
        let now = Utc::now();
        let id = acquire(&db, &json!({"id": "b1", "parent": "read", "description": "Read aloud"}), "e1").unwrap();
        assert_eq!(id, "b1");
        // equivalent proposal returns same id
        let id2 = acquire(&db, &json!({"id": "b2", "parent": "read", "description": "Read aloud"}), "e2").unwrap();
        assert_eq!(id2, "b1");
        assert!(acquire(&db, &json!({"id": "eat", "parent": "read", "description": "x"}), "e3").is_err());
        let mut config = json!({"character_id": "ava", "behavior_settings": {"interval_seconds": 3600, "capabilities": ["read"], "contacts": {}}});
        let request = json!({
            "event": {"id": "e1"},
            "tick": {"next_history": {"activity": "awake"}},
            "behavior_context": {"possibilities": [{"id": "read", "available": true}], "acquired": []},
        });
        let choice = json!({"choice": "select", "branch": "read"});
        let res = record_choice(&db, &config, &request, &choice, None, now).unwrap();
        assert_eq!(res["status"], json!("selected"));
        let request2 = json!({
            "event": {"id": "e1"},
            "tick": {"next_history": {"activity": "awake"}},
            "behavior_context": {"possibilities": [{"id": "eat", "available": false}], "acquired": []},
        });
        let res = record_choice(&db, &config, &request2, &json!({"choice": "select", "branch": "eat"}), None, now).unwrap();
        assert_eq!(res["status"], json!("unavailable"));
        config.as_object_mut().unwrap().insert("unused".to_string(), json!(0));
    }

    #[test]
    fn delivery_claim_and_acknowledge() {
        let db = Connection::open_in_memory().unwrap();
        ensure_schema(&db).unwrap();
        db.execute("CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT)", []).unwrap();
        let now = Utc::now();
        let settings = json!({"interval_seconds": 3600, "capabilities": [], "contacts": {"bob": {"channel": "dm"}}});
        let mut config = json!({"character_id": "ava", "behavior_settings": settings});
        let request = json!({
            "event": {"id": "e1"},
            "tick": {"next_history": {"activity": "awake"}},
            "behavior_context": {"possibilities": [], "acquired": []},
        });
        let choice = json!({"choice": "select", "branch": "contact", "recipient": "bob", "message": "hello"});
        let res = record_choice(&db, &config, &request, &choice, None, now).unwrap();
        assert_eq!(res["status"], json!("pending"));
        let claimed = claim(&db, &config, now).unwrap().unwrap();
        assert_eq!(claimed["recipient"], json!("bob"));
        assert_eq!(claimed["message"], json!("hello"));
        let ack = acknowledge(&db, &json!({"id": claimed["id"], "status": "sent"}), now).unwrap();
        assert_eq!(ack["status"], json!("sent"));
        // re-acking the same status is a no-op success (current status == requested)
        assert!(acknowledge(&db, &json!({"id": claimed["id"], "status": "sent"}), now).is_ok());
        // but a different terminal status after completion fails
        assert!(acknowledge(&db, &json!({"id": claimed["id"], "status": "failed"}), now).is_err());
        config.as_object_mut().unwrap().remove("unused");
    }
}
