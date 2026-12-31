//! Goal evolution and relationship memory.
//!
//! Port of `goal_evolution.py` (goal/motivation event recording over the
//! runtime config) and `relationship_memory.py` (per-character SQLite
//! relationship records with scene-time drift projection).

use serde_json::{json, Map, Value};

/// Errors produced by the goals crate.
#[derive(Debug, thiserror::Error)]
pub enum GoalError {
    #[error("{0}")]
    Invalid(String),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, GoalError>;

fn invalid(msg: impl Into<String>) -> GoalError {
    GoalError::Invalid(msg.into())
}

/// Round to two decimal places (approximates Python `round(x, 2)`).
fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Fetch or initialize an object entry in a JSON value.
fn entry_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    let map = value.as_object_mut().expect("value is object");
    map.entry(key.to_string()).or_insert(Value::Null)
}

/// Port of `goal_evolution.py`: interpret host-observed choices and changes
/// to a character's goals.
pub mod goal_evolution {
    use super::*;

    pub const STATUSES: &[&str] = &["active", "blocked", "dormant", "completed", "abandoned"];
    pub const CHOICES: &[&str] = &["pursued", "passed", "prevented"];
    pub const GOAL_FIELDS: &[&str] = &["objective", "motivation", "horizon", "progress", "status", "commitment"];

    /// Overlay only changed fields. Preserve legacy goal descriptions and
    /// log-only goals.
    pub fn current_goals(authored: &Value, durable: &Value, runtime: &Value) -> Value {
        let mut goals = Map::new();
        for layer in [authored, durable, runtime] {
            let Some(layer_map) = layer.as_object() else {
                continue; // Unkeyed legacy notes stay in the original card passed to the host.
            };
            for (goal_id, fields) in layer_map {
                let entry = goals
                    .entry(goal_id.clone())
                    .or_insert_with(|| json!({"status": "active"}));
                match fields {
                    Value::String(text) => {
                        entry.as_object_mut().expect("entry object").insert("objective".to_string(), json!(text));
                    }
                    Value::Object(map) => {
                        let entry_map = entry.as_object_mut().expect("entry object");
                        for (k, v) in map {
                            entry_map.insert(k.clone(), v.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        Value::Object(goals)
    }

    /// Apply one resolved turn's observations and goal amendments to its
    /// runtime state.
    pub fn record_goal_events(config: &mut Value, request: &Value, changes: &Value) -> Result<()> {
        let Some(changes_map) = changes.as_object() else {
            return Err(invalid("goal_events must be a mapping keyed by goal ID"));
        };
        let known = match request.get("current_goals") {
            Some(v) => v.clone(),
            None => current_goals(
                &request.get("goals").cloned().unwrap_or(Value::Null),
                &request.get("goal_updates").cloned().unwrap_or(Value::Null),
                &config.get("goal_changes").cloned().unwrap_or(Value::Null),
            ),
        };
        let known_ids: std::collections::HashSet<&str> = known
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let event_id = request
            .get("event")
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("request.event.id is required"))?;
        let at = request
            .get("at")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("request.at is required"))?;
        for (goal_id, change) in changes_map {
            if goal_id.trim().is_empty() || !change.is_object() {
                return Err(invalid("Each goal event requires a nonempty goal ID and an object"));
            }
            let change_map = change.as_object().expect("checked object");
            let unknown: Vec<&String> = change_map
                .keys()
                .filter(|k| !GOAL_FIELDS.contains(&k.as_str()) && *k != "evidence" && *k != "choice")
                .collect();
            if !unknown.is_empty()
                || change_map.values().any(|v| !v.is_string() || v.as_str().map_or(true, |s| s.trim().is_empty()))
            {
                return Err(invalid("Goal events require known fields with nonempty text values"));
            }
            if !change_map.contains_key("evidence") {
                return Err(invalid("Describe the observed event or choice supporting the goal event"));
            }
            if !known_ids.contains(goal_id.as_str()) && !change_map.contains_key("objective") {
                return Err(invalid("A newly formed goal requires an objective"));
            }
            if let Some(status) = change_map.get("status") {
                if !STATUSES.contains(&status.as_str().unwrap_or("")) {
                    return Err(invalid("Unknown goal status"));
                }
            }
            let fields: Map<String, Value> = change_map
                .iter()
                .filter(|(k, _)| GOAL_FIELDS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if fields.is_empty() && !change_map.contains_key("choice") {
                return Err(invalid("A goal event requires a choice or a goal amendment"));
            }
            let summary = entry_mut(entry_mut(config, "goal_evidence"), goal_id);
            if !summary.is_object() {
                *summary = json!({"choices": {}});
            }
            if let Some(choice) = change_map.get("choice") {
                let choice = choice.as_str().expect("checked string");
                if !CHOICES.contains(&choice) {
                    return Err(invalid("Goal choice must be pursued, passed, or prevented"));
                }
                let choices = entry_mut(summary, "choices");
                if !choices.is_object() {
                    *choices = Value::Object(Map::new());
                }
                let count = choices.get(choice).and_then(Value::as_i64).unwrap_or(0) + 1;
                choices
                    .as_object_mut()
                    .expect("choices object")
                    .insert(choice.to_string(), json!(count));
            }
            let summary_obj = summary.as_object_mut().expect("summary object");
            summary_obj.insert("last_event".to_string(), json!(event_id));
            summary_obj.insert("at".to_string(), json!(at));
            summary_obj.insert("evidence".to_string(), change_map["evidence"].clone());
            if !fields.is_empty() {
                let changes_entry = entry_mut(entry_mut(config, "goal_changes"), goal_id);
                if !changes_entry.is_object() {
                    *changes_entry = Value::Object(Map::new());
                }
                for (k, v) in fields {
                    changes_entry.as_object_mut().expect("object").insert(k, v);
                }
            }
        }
        Ok(())
    }

    pub const MOTIVATION_STATUSES: &[&str] = &["active", "dormant", "abandoned"];
    pub const MOTIVATION_FIELDS: &[&str] = &["reason", "strength", "status"];

    /// Overlay experience-driven changes while retaining authored motivation
    /// details.
    pub fn current_motivations(authored: &Value, changes: &Value) -> Value {
        let Some(changes_map) = changes.as_object() else {
            return authored.clone();
        };
        if changes_map.is_empty() {
            return authored.clone();
        }
        let mut current = authored.as_object().cloned().unwrap_or_default();
        for (key, amendment) in changes_map {
            let original = current.get(key).cloned();
            let original = match original {
                Some(Value::String(s)) => json!({"reason": s}),
                Some(v @ Value::Number(_)) => json!({"strength": v}),
                Some(v @ Value::Object(_)) => v,
                _ => amendment.clone(),
            };
            let mut merged = original.as_object().cloned().unwrap_or_default();
            if let Some(amend_map) = amendment.as_object() {
                for (k, v) in amend_map {
                    merged.insert(k.clone(), v.clone());
                }
            }
            current.insert(key.clone(), Value::Object(merged));
        }
        Value::Object(current)
    }

    /// Record the character's reassessment and the scene time of its evidence.
    pub fn record_motivation_events(config: &mut Value, request: &Value, changes: &Value) -> Result<()> {
        let Some(changes_map) = changes.as_object() else {
            return Err(invalid("motivation_events must be a mapping keyed by motivation ID"));
        };
        let known = request.get("motivations").cloned().unwrap_or(Value::Null);
        let known_ids: std::collections::HashSet<&str> = known
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let event_id = request
            .get("event")
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("request.event.id is required"))?;
        let at = request
            .get("at")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("request.at is required"))?;
        for (key, change) in changes_map {
            if key.trim().is_empty() || !change.is_object() {
                return Err(invalid("Each motivation event requires a nonempty ID and an object"));
            }
            let change_map = change.as_object().expect("checked object");
            let evidence = change_map.get("evidence").and_then(Value::as_str);
            let fields: Map<String, Value> = change_map
                .iter()
                .filter(|(k, _)| MOTIVATION_FIELDS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let unknown = change_map.keys().any(|k| !MOTIVATION_FIELDS.contains(&k.as_str()) && k != "evidence");
            if evidence.map_or(true, |e| e.trim().is_empty()) || fields.is_empty() || unknown {
                return Err(invalid("Motivation events require evidence and a supported change"));
            }
            if !known_ids.contains(key.as_str()) && !fields.contains_key("reason") {
                return Err(invalid("A new motivation requires a reason"));
            }
            if let Some(reason) = fields.get("reason") {
                if !reason.is_string() || reason.as_str().map_or(true, |r| r.trim().is_empty()) {
                    return Err(invalid("Motivation reason must be nonempty text"));
                }
            }
            if let Some(strength) = fields.get("strength") {
                let ok = strength.as_i64().map_or(false, |s| (0..=100).contains(&s));
                if !ok {
                    return Err(invalid("Motivation strength must be an integer from 0 to 100"));
                }
            }
            if let Some(status) = fields.get("status") {
                if !status.is_string() || !MOTIVATION_STATUSES.contains(&status.as_str().unwrap_or("")) {
                    return Err(invalid("Unknown motivation status"));
                }
            }
            let changes_entry = entry_mut(entry_mut(config, "motivation_changes"), key);
            if !changes_entry.is_object() {
                *changes_entry = Value::Object(Map::new());
            }
            for (k, v) in fields {
                changes_entry.as_object_mut().expect("object").insert(k, v);
            }
            let evidence_entry = entry_mut(config, "motivation_evidence");
            if !evidence_entry.is_object() {
                *evidence_entry = Value::Object(Map::new());
            }
            let mut record = Map::new();
            record.insert("at".to_string(), json!(at));
            record.insert("event_id".to_string(), json!(event_id));
            record.insert("evidence".to_string(), json!(evidence.expect("checked")));
            evidence_entry.as_object_mut().expect("object").insert(key.clone(), Value::Object(record));
        }
        Ok(())
    }
}

/// Port of `relationship_memory.py`: per-character SQLite relationship
/// records and their scene-time projections.
pub mod relationship_memory {
    use super::*;
    use chrono::{DateTime, NaiveDateTime, Utc};
    use rusqlite::{Connection, OptionalExtension};

    /// Single-axis updates keep the two compatibility names aligned.
    pub fn safety_alias(key: &str) -> Option<&'static str> {
        match key {
            "trust" => Some("emotional_safety"),
            "emotional_safety" => Some("trust"),
            _ => None,
        }
    }

    fn parse_iso_utc(at: &str) -> Option<DateTime<Utc>> {
        if let Ok(dt) = DateTime::parse_from_rfc3339(at) {
            return Some(dt.with_timezone(&Utc));
        }
        for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
            if let Ok(naive) = NaiveDateTime::parse_from_str(at, fmt) {
                return Some(naive.and_utc());
            }
        }
        None
    }

    /// Move embedded records and mark the runtime in the caller's transaction.
    pub fn initialize(db: &Connection, config: &mut Value) -> Result<()> {
        db.execute(
            "CREATE TABLE IF NOT EXISTS relationships (
                target TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL
            )",
            [],
        )?;
        if let Some(relationships) = config.as_object_mut().and_then(|m| m.remove("relationships")) {
            if let Some(map) = relationships.as_object() {
                for (target, entry) in map {
                    db.execute(
                        "INSERT INTO relationships(target, data) VALUES (?, ?)",
                        rusqlite::params![target, serde_json::to_string(entry)?],
                    )?;
                }
            }
        }
        config
            .as_object_mut()
            .expect("config object")
            .insert("relationship_store_version".to_string(), json!(1));
        Ok(())
    }

    pub fn validate_target(target: &Value) -> Result<String> {
        let Some(t) = target.as_str() else {
            return Err(invalid("relationship target must be a nonempty identifier of at most 160 characters"));
        };
        let trimmed_len = t.trim().chars().count();
        if trimmed_len == 0 || trimmed_len > 160 {
            return Err(invalid("relationship target must be a nonempty identifier of at most 160 characters"));
        }
        Ok(t.to_string())
    }

    /// Read only this speaker, projecting drift from the last recorded change.
    pub fn state_at(db: &Connection, target: &str, at: Option<&str>, baselines: &Value) -> Result<Value> {
        validate_target(&json!(target))?;
        let row: Option<String> = db
            .query_row("SELECT data FROM relationships WHERE target=?", [target], |r| r.get(0))
            .optional()?;
        let Some(data) = row else {
            let authored = baselines.get(target).cloned().unwrap_or(Value::Null);
            let authored = authored.as_object().cloned().unwrap_or_default();
            let mut base = Map::new();
            for (k, v) in &authored {
                if let Some(n) = v.as_f64() {
                    if (0.0..=100.0).contains(&n) {
                        base.insert(k.clone(), json!(n));
                    }
                }
            }
            for key in ["trust", "emotional_safety"] {
                if let Some(v) = base.get(key).cloned() {
                    let alias = safety_alias(key).expect("alias");
                    base.entry(alias.to_string()).or_insert(v);
                }
            }
            let mut entry = Map::new();
            entry.insert("baseline".to_string(), Value::Object(base.clone()));
            entry.insert("values".to_string(), Value::Object(base));
            entry.insert("drift_per_day".to_string(), json!({}));
            entry.insert("updated_at".to_string(), json!(at.unwrap_or("")));
            return Ok(Value::Object(entry));
        };
        let mut entry: Value = serde_json::from_str(&data)?;
        let last = entry.get("updated_at").and_then(Value::as_str).map(str::to_string);
        let drift = entry.get("drift_per_day").cloned().unwrap_or(json!({}));
        if let (Some(last), Some(at), Some(drift_map)) = (last, at, drift.as_object()) {
            if !drift_map.is_empty() {
                if let (Some(last_dt), Some(at_dt)) = (parse_iso_utc(&last), parse_iso_utc(at)) {
                    let days = ((at_dt - last_dt).num_seconds() as f64 / 86400.0).max(0.0);
                    let baseline = entry.get("baseline").cloned().unwrap_or(json!({}));
                    let baseline_map = baseline.as_object().cloned().unwrap_or_default();
                    let values = entry_mut(&mut entry, "values");
                    let values_map = values.as_object_mut().expect("values object");
                    for (key, rate) in drift_map {
                        let Some(rate) = rate.as_f64() else { continue };
                        let Some(value) = values_map.get(key).and_then(Value::as_f64) else { continue };
                        let baseline_v = baseline_map.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                        let step = rate.abs() * days;
                        let projected = if value < baseline_v {
                            baseline_v.min(value + step)
                        } else {
                            baseline_v.max(value - step)
                        };
                        values_map.insert(key.clone(), json!(round2(projected)));
                    }
                }
            }
        }
        if let Some(at) = at {
            entry
                .as_object_mut()
                .expect("entry object")
                .insert("updated_at".to_string(), json!(at));
        }
        Ok(entry)
    }

    /// Apply one relationship change and persist the updated record.
    pub fn apply_change(
        db: &Connection,
        change: &Value,
        at: Option<&str>,
        baselines: &Value,
        speaker: Option<&str>,
    ) -> Result<Value> {
        let Some(change_map) = change.as_object() else {
            return Err(invalid("relationship_change must be a mapping"));
        };
        let target_value = change_map
            .get("target")
            .cloned()
            .or_else(|| speaker.map(|s| Value::String(s.to_string())));
        let target = validate_target(&target_value.unwrap_or(Value::Null))?;
        if let Some(speaker) = speaker {
            if target != speaker {
                return Err(invalid("Incoming relationship change must refer to the current speaker"));
            }
        }
        let Some(deltas) = change_map.get("delta").and_then(Value::as_object) else {
            return Err(invalid("relationship_change.delta must contain 1-16 dimensions"));
        };
        if deltas.is_empty() || deltas.len() > 16 {
            return Err(invalid("relationship_change.delta must contain 1-16 dimensions"));
        }
        let mut entry = state_at(db, &target, at, baselines)?;
        {
            let baseline = entry.get("baseline").cloned().unwrap_or(json!({}));
            let baseline_map = baseline.as_object().cloned().unwrap_or_default();
            let values = entry_mut(&mut entry, "values");
            if !values.is_object() {
                *values = Value::Object(Map::new());
            }
            let values_map = values.as_object_mut().expect("values object");
            for (key, amount) in deltas {
                if key.is_empty() || key.chars().count() > 60 {
                    return Err(invalid("relationship dimensions and finite numeric deltas required"));
                }
                let Some(amount) = amount.as_f64() else {
                    return Err(invalid("relationship dimensions and finite numeric deltas required"));
                };
                if !amount.is_finite() {
                    return Err(invalid("relationship dimensions and finite numeric deltas required"));
                }
                let prior = values_map
                    .get(key)
                    .and_then(Value::as_f64)
                    .or_else(|| {
                        safety_alias(key)
                            .and_then(|a| values_map.get(a).and_then(Value::as_f64))
                            .or_else(|| baseline_map.get(key).and_then(Value::as_f64))
                    })
                    .unwrap_or(0.0);
                values_map.insert(key.clone(), json!(round2((prior + amount).clamp(0.0, 100.0))));
            }
            // Single-axis updates keep the two compatibility names aligned.
            let changed_safety: Vec<&String> = deltas
                .keys()
                .filter(|k| matches!(k.as_str(), "trust" | "emotional_safety"))
                .collect();
            if changed_safety.len() == 1 {
                let changed = changed_safety[0];
                let alias = safety_alias(changed.as_str()).expect("alias");
                if let Some(v) = values_map.get(changed.as_str()).cloned() {
                    if values_map.contains_key(alias) {
                        values_map.insert(alias.to_string(), v);
                    }
                }
            }
        }
        if let Some(drift) = change_map.get("drift_per_day") {
            let Some(drift_map) = drift.as_object() else {
                return Err(invalid("drift_per_day must contain nonnegative numeric rates for known dimensions"));
            };
            let values = entry.get("values").cloned().unwrap_or(json!({}));
            let values_map = values.as_object().cloned().unwrap_or_default();
            for (k, v) in drift_map {
                let rate = v.as_f64();
                if !values_map.contains_key(k)
                    || rate.map_or(true, |r| !(0.0..=100.0).contains(&r))
                {
                    return Err(invalid("drift_per_day must contain nonnegative numeric rates for known dimensions"));
                }
            }
            let drift_entry = entry_mut(&mut entry, "drift_per_day");
            if !drift_entry.is_object() {
                *drift_entry = Value::Object(Map::new());
            }
            for (k, v) in drift_map {
                drift_entry.as_object_mut().expect("object").insert(k.clone(), v.clone());
            }
        }
        db.execute(
            "INSERT INTO relationships(target, data) VALUES (?, ?)
             ON CONFLICT(target) DO UPDATE SET data=excluded.data",
            rusqlite::params![target, serde_json::to_string(&entry)?],
        )?;
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn current_goals_overlays_layers() {
        let authored = json!({"g1": "legacy description", "g2": {"objective": "rest", "progress": "10%"}});
        let durable = json!({"g2": {"progress": "40%"}, "g3": {"objective": "log-only"}});
        let runtime = json!({"g1": {"status": "completed"}});
        let goals = goal_evolution::current_goals(&authored, &durable, &runtime);
        assert_eq!(goals["g1"]["objective"], json!("legacy description"));
        assert_eq!(goals["g1"]["status"], json!("completed"));
        assert_eq!(goals["g2"]["progress"], json!("40%"));
        assert_eq!(goals["g2"]["objective"], json!("rest"));
        assert_eq!(goals["g3"]["status"], json!("active"));
    }

    #[test]
    fn record_goal_events_validates_and_applies() {
        let mut config = json!({});
        let request = json!({
            "event": {"id": "e1"}, "at": "2024-01-01T00:00:00+00:00",
            "current_goals": {"g1": {"objective": "rest"}}
        });
        goal_evolution::record_goal_events(
            &mut config,
            &request,
            &json!({"g1": {"choice": "pursued", "evidence": "slept well", "progress": "50%"}}),
        )
        .expect("record");
        assert_eq!(config["goal_evidence"]["g1"]["choices"]["pursued"], json!(1));
        assert_eq!(config["goal_evidence"]["g1"]["last_event"], json!("e1"));
        assert_eq!(config["goal_changes"]["g1"]["progress"], json!("50%"));
        // unknown field
        assert!(goal_evolution::record_goal_events(
            &mut config,
            &request,
            &json!({"g1": {"evidence": "x", "bogus": "y"}}),
        )
        .is_err());
        // missing evidence
        assert!(goal_evolution::record_goal_events(&mut config, &request, &json!({"g1": {"choice": "passed"}})).is_err());
        // new goal requires objective
        assert!(goal_evolution::record_goal_events(
            &mut config,
            &request,
            &json!({"g9": {"choice": "pursued", "evidence": "x"}}),
        )
        .is_err());
        // new goal with objective works
        goal_evolution::record_goal_events(
            &mut config,
            &request,
            &json!({"g9": {"choice": "prevented", "evidence": "saw it", "objective": "new thing"}}),
        )
        .expect("new goal");
        assert_eq!(config["goal_changes"]["g9"]["objective"], json!("new thing"));
        // bad status / bad choice
        assert!(goal_evolution::record_goal_events(
            &mut config,
            &request,
            &json!({"g1": {"status": "weird", "evidence": "x"}}),
        )
        .is_err());
        assert!(goal_evolution::record_goal_events(
            &mut config,
            &request,
            &json!({"g1": {"choice": "maybe", "evidence": "x"}}),
        )
        .is_err());
    }

    #[test]
    fn motivation_layers_and_events() {
        let authored = json!({"m1": "fear of abandonment", "m2": {"reason": "curiosity", "strength": 40}});
        let changes = json!({"m2": {"strength": 80}, "m1": {"status": "dormant"}});
        let current = goal_evolution::current_motivations(&authored, &changes);
        assert_eq!(current["m1"]["reason"], json!("fear of abandonment"));
        assert_eq!(current["m1"]["status"], json!("dormant"));
        assert_eq!(current["m2"]["strength"], json!(80));
        assert_eq!(current["m2"]["reason"], json!("curiosity"));

        let mut config = json!({});
        let request = json!({"event": {"id": "e2"}, "at": "2024-01-02T00:00:00+00:00", "motivations": {"m2": {}}});
        goal_evolution::record_motivation_events(
            &mut config,
            &request,
            &json!({"m2": {"evidence": "explored", "strength": 55}}),
        )
        .expect("motivation event");
        assert_eq!(config["motivation_changes"]["m2"]["strength"], json!(55));
        assert_eq!(config["motivation_evidence"]["m2"]["event_id"], json!("e2"));
        // strength bounds
        assert!(goal_evolution::record_motivation_events(
            &mut config,
            &request,
            &json!({"m2": {"evidence": "x", "strength": 101}}),
        )
        .is_err());
        // new motivation requires reason
        assert!(goal_evolution::record_motivation_events(
            &mut config,
            &request,
            &json!({"m9": {"evidence": "x", "strength": 10}}),
        )
        .is_err());
        // unknown status
        assert!(goal_evolution::record_motivation_events(
            &mut config,
            &request,
            &json!({"m2": {"evidence": "x", "status": "paused"}}),
        )
        .is_err());
    }

    #[test]
    fn relationship_initialize_and_state() {
        let db = Connection::open_in_memory().unwrap();
        let mut config = json!({"relationships": {"mira": {"trust": 70, "warmth": 60}}});
        relationship_memory::initialize(&db, &mut config).expect("init");
        assert!(config.get("relationships").is_none());
        assert_eq!(config["relationship_store_version"], json!(1));
        // baseline fallback keeps the safety alias aligned
        let state = relationship_memory::state_at(&db, "noa", Some("2024-01-01T00:00:00+00:00"), &json!({"noa": {"trust": 50, "junk": "x"}})).expect("state");
        assert_eq!(state["values"]["trust"], json!(50.0));
        assert_eq!(state["values"]["emotional_safety"], json!(50.0));
        assert!(state["baseline"].get("junk").is_none());
    }

    #[test]
    fn relationship_apply_change_clamps_and_aliases() {
        let db = Connection::open_in_memory().unwrap();
        let mut config = json!({});
        relationship_memory::initialize(&db, &mut config).expect("init");
        let baselines = json!({"mira": {"emotional_safety": 40}});
        let change = json!({
            "target": "mira", "delta": {"trust": 150.0, "warmth": -10.0},
            "drift_per_day": {"warmth": 2.0}
        });
        let entry = relationship_memory::apply_change(&db, &change, Some("2024-01-01T00:00:00+00:00"), &baselines, Some("mira")).expect("apply");
        assert_eq!(entry["values"]["trust"], json!(100.0));
        // single-axis safety update aligns the alias
        assert_eq!(entry["values"]["emotional_safety"], json!(100.0));
        assert_eq!(entry["values"]["warmth"], json!(0.0));
        assert_eq!(entry["drift_per_day"]["warmth"], json!(2.0));
        // speaker mismatch rejected
        assert!(relationship_memory::apply_change(&db, &change, None, &baselines, Some("other")).is_err());
        // drift requires known dimensions
        assert!(relationship_memory::apply_change(
            &db,
            &json!({"target": "mira", "delta": {"trust": 1.0}, "drift_per_day": {"unknown": 1.0}}),
            None,
            &baselines,
            None,
        )
        .is_err());
        // too many deltas
        let big: Map<String, Value> = (0..17).map(|i| (format!("d{i}"), json!(1.0))).collect();
        assert!(relationship_memory::apply_change(
            &db,
            &json!({"target": "mira", "delta": Value::Object(big)}),
            None,
            &baselines,
            None,
        )
        .is_err());
        // drift projection moves values toward baseline over days
        let state = relationship_memory::state_at(&db, "mira", Some("2024-01-11T00:00:00+00:00"), &baselines).expect("state");
        // warmth 0 with baseline 0: stays 0; check trust unchanged and updated_at advanced
        assert_eq!(state["values"]["trust"], json!(100.0));
        assert_eq!(state["updated_at"], json!("2024-01-11T00:00:00+00:00"));
    }

    #[test]
    fn relationship_drift_projects_toward_baseline() {
        let db = Connection::open_in_memory().unwrap();
        let mut config = json!({});
        relationship_memory::initialize(&db, &mut config).expect("init");
        let baselines = json!({"mira": {"trust": 50}});
        let change = json!({"target": "mira", "delta": {"trust": 40.0}, "drift_per_day": {"trust": 5.0}});
        let entry = relationship_memory::apply_change(&db, &change, Some("2024-01-01T00:00:00+00:00"), &baselines, None).expect("apply");
        assert_eq!(entry["values"]["trust"], json!(90.0));
        // 10 days later, drift of 5/day = 50 toward baseline 50 -> 90-50=40 -> clamped at baseline 50
        let state = relationship_memory::state_at(&db, "mira", Some("2024-01-11T00:00:00+00:00"), &baselines).expect("state");
        assert_eq!(state["values"]["trust"], json!(50.0));
        // 2 days later from the stored updated_at: 90 - 10 = 80
        let state = relationship_memory::state_at(&db, "mira", Some("2024-01-03T00:00:00+00:00"), &baselines).expect("state");
        assert_eq!(state["values"]["trust"], json!(80.0));
    }

    #[test]
    fn validate_target_rules() {
        assert_eq!(relationship_memory::validate_target(&json!("mira")).unwrap(), "mira");
        assert!(relationship_memory::validate_target(&json!("")).is_err());
        assert!(relationship_memory::validate_target(&json!("   ")).is_err());
        assert!(relationship_memory::validate_target(&json!("x".repeat(161))).is_err());
        assert!(relationship_memory::validate_target(&json!(42)).is_err());
    }
}
