//! Port of `goal_evolution.py` (goal/motivation overlays and event recording).

use super::*;
use serde_json::{json, Map, Value};

pub const STATUSES: [&str; 5] = ["active", "blocked", "dormant", "completed", "abandoned"];
pub const CHOICES: [&str; 3] = ["pursued", "passed", "prevented"];
const GOAL_FIELDS: [&str; 6] = ["objective", "motivation", "horizon", "progress", "status", "commitment"];
pub const MOTIVATION_STATUSES: [&str; 3] = ["active", "dormant", "abandoned"];
const MOTIVATION_FIELDS: [&str; 3] = ["reason", "strength", "status"];

/// Overlay authored/durable/runtime goal layers (current_goals).
pub fn current_goals(authored: &Json, durable: &Json, runtime: &Json) -> Json {
    let mut goals = Map::new();
    for layer in [authored, durable, runtime] {
        let Some(layer_obj) = layer.as_object() else { continue };
        for (goal_id, fields) in layer_obj {
            let entry = goals.entry(goal_id.clone()).or_insert(json!({"status": "active"}));
            let entry_obj = entry.as_object_mut().unwrap();
            if let Some(text) = fields.as_str() {
                entry_obj.insert("objective".to_string(), json!(text));
            } else if let Some(fields_obj) = fields.as_object() {
                for (k, v) in fields_obj {
                    entry_obj.insert(k.clone(), v.clone());
                }
            }
        }
    }
    Json::Object(goals)
}

/// record_goal_events: apply one resolved turn's goal amendments.
pub fn record_goal_events(config: &mut Json, request: &Json, changes: &Json) -> Result<()> {
    let Some(changes_obj) = changes.as_object() else {
        return Err(LoopError::invalid("goal_events must be a mapping keyed by goal ID"));
    };
    let known = match get(request, "current_goals") {
        Some(v) if !v.is_null() => v.clone(),
        _ => current_goals(
            &request.get("goals").cloned().unwrap_or(Value::Null).or_empty_array_object(),
            &request.get("goal_updates").cloned().unwrap_or(Value::Null).or_empty_array_object(),
            &config.get("goal_changes").cloned().unwrap_or(Value::Null).or_empty_array_object(),
        ),
    };
    let known_obj = known.as_object().cloned().unwrap_or_default();
    for (goal_id, change) in changes_obj {
        if goal_id.trim().is_empty() || !matches!(change, Value::Object(_)) {
            return Err(LoopError::invalid("Each goal event requires a nonempty goal ID and an object"));
        }
        let change_obj = change.as_object().unwrap();
        let unknown = change_obj
            .keys()
            .any(|k| !GOAL_FIELDS.contains(&k.as_str()) && !matches!(k.as_str(), "evidence" | "choice"));
        if unknown || change_obj.values().any(|v| !matches!(v, Value::String(t) if !t.trim().is_empty())) {
            return Err(LoopError::invalid("Goal events require known fields with nonempty text values"));
        }
        if !change_obj.contains_key("evidence") {
            return Err(LoopError::invalid("Describe the observed event or choice supporting the goal event"));
        }
        if !known_obj.contains_key(goal_id) && !change_obj.contains_key("objective") {
            return Err(LoopError::invalid("A newly formed goal requires an objective"));
        }
        if let Some(status) = change_obj.get("status").and_then(s) {
            if !STATUSES.contains(&status) {
                return Err(LoopError::invalid("Unknown goal status"));
            }
        }
        let fields: Map<String, Json> = change_obj
            .iter()
            .filter(|(k, _)| GOAL_FIELDS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if fields.is_empty() && !change_obj.contains_key("choice") {
            return Err(LoopError::invalid("A goal event requires a choice or a goal amendment"));
        }
        let cfg = config.as_object_mut().unwrap();
        let evidence_map = cfg.entry("goal_evidence".to_string()).or_insert(Json::Object(Map::new()));
        let summary = evidence_map
            .as_object_mut()
            .unwrap()
            .entry(goal_id.clone())
            .or_insert(json!({"choices": {}}));
        let summary_obj = summary.as_object_mut().unwrap();
        if let Some(choice) = change_obj.get("choice").and_then(s) {
            if !CHOICES.contains(&choice) {
                return Err(LoopError::invalid("Goal choice must be pursued, passed, or prevented"));
            }
            let counts = summary_obj.entry("choices".to_string()).or_insert(json!({}));
            let counts_obj = counts.as_object_mut().unwrap();
            let n = counts_obj.get(choice).and_then(|v| v.as_i64()).unwrap_or(0) + 1;
            counts_obj.insert(choice.to_string(), json!(n));
        }
        let event_id = request.get("event").and_then(|e| get_s(e, "id")).unwrap_or("").to_string();
        summary_obj.insert("last_event".to_string(), json!(event_id));
        summary_obj.insert("at".to_string(), json!(get_s(request, "at").unwrap_or("")));
        summary_obj.insert("evidence".to_string(), change_obj["evidence"].clone());
        if !fields.is_empty() {
            let changes_map = cfg.entry("goal_changes".to_string()).or_insert(Json::Object(Map::new()));
            let entry = changes_map
                .as_object_mut()
                .unwrap()
                .entry(goal_id.clone())
                .or_insert(Json::Object(Map::new()));
            for (k, v) in fields {
                entry.as_object_mut().unwrap().insert(k, v);
            }
        }
    }
    Ok(())
}

/// current_motivations: overlay experience-driven changes.
pub fn current_motivations(authored: &Json, changes: &Json) -> Json {
    let Some(changes_obj) = changes.as_object() else {
        return authored.clone();
    };
    if changes_obj.is_empty() {
        return authored.clone();
    }
    let mut current = authored.as_object().cloned().unwrap_or_default();
    for (key, amendment) in changes_obj {
        let original = current.get(key).cloned();
        let base: Map<String, Json> = match original {
            Some(Value::String(t)) => {
                let mut m = Map::new();
                m.insert("reason".to_string(), json!(t));
                m
            }
            Some(v @ Value::Number(_)) => {
                let mut m = Map::new();
                m.insert("strength".to_string(), v);
                m
            }
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let mut merged = base;
        if let Some(amend) = amendment.as_object() {
            for (k, v) in amend {
                merged.insert(k.clone(), v.clone());
            }
        }
        current.insert(key.clone(), Json::Object(merged));
    }
    Json::Object(current)
}

/// record_motivation_events.
pub fn record_motivation_events(config: &mut Json, request: &Json, changes: &Json) -> Result<()> {
    let Some(changes_obj) = changes.as_object() else {
        return Err(LoopError::invalid("motivation_events must be a mapping keyed by motivation ID"));
    };
    let known_obj = request.get("motivations").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    for (key, change) in changes_obj {
        if key.trim().is_empty() || !matches!(change, Value::Object(_)) {
            return Err(LoopError::invalid("Each motivation event requires a nonempty ID and an object"));
        }
        let change_obj = change.as_object().unwrap();
        let evidence = change_obj.get("evidence").and_then(s);
        let fields: Map<String, Json> = change_obj
            .iter()
            .filter(|(k, _)| MOTIVATION_FIELDS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if evidence.map(|e| e.trim().is_empty()).unwrap_or(true)
            || fields.is_empty()
            || change_obj.keys().any(|k| !MOTIVATION_FIELDS.contains(&k.as_str()) && k != "evidence")
        {
            return Err(LoopError::invalid("Motivation events require evidence and a supported change"));
        }
        if !known_obj.contains_key(key) && !fields.contains_key("reason") {
            return Err(LoopError::invalid("A new motivation requires a reason"));
        }
        if let Some(reason) = fields.get("reason").and_then(s) {
            if reason.trim().is_empty() {
                return Err(LoopError::invalid("Motivation reason must be nonempty text"));
            }
        }
        if let Some(strength) = fields.get("strength") {
            match i(strength) {
                Some(n) if (0..=100).contains(&n) => {}
                _ => return Err(LoopError::invalid("Motivation strength must be an integer from 0 to 100")),
            }
        }
        if let Some(status) = fields.get("status").and_then(s) {
            if !MOTIVATION_STATUSES.contains(&status) {
                return Err(LoopError::invalid("Unknown motivation status"));
            }
        }
        let cfg = config.as_object_mut().unwrap();
        let changes_map = cfg.entry("motivation_changes".to_string()).or_insert(Json::Object(Map::new()));
        let entry = changes_map
            .as_object_mut()
            .unwrap()
            .entry(key.clone())
            .or_insert(Json::Object(Map::new()));
        for (k, v) in &fields {
            entry.as_object_mut().unwrap().insert(k.clone(), v.clone());
        }
        let evidence_map = cfg.entry("motivation_evidence".to_string()).or_insert(Json::Object(Map::new()));
        evidence_map.as_object_mut().unwrap().insert(
            key.clone(),
            json!({
                "at": get_s(request, "at").unwrap_or(""),
                "event_id": request.get("event").and_then(|e| get_s(e, "id")).unwrap_or(""),
                "evidence": evidence.unwrap_or(""),
            }),
        );
    }
    Ok(())
}

/// Helper for overlaying possibly-null maps as empty objects.
trait OrEmptyObject {
    fn or_empty_array_object(self) -> Json;
}
impl OrEmptyObject for Json {
    fn or_empty_array_object(self) -> Json {
        if self.is_null() {
            Json::Object(Map::new())
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn current_goals_overlays_layers() {
        let authored = json!({"g1": "Do the thing", "g2": {"objective": "B", "status": "active"}});
        let durable = json!({"g2": {"progress": "50%"}});
        let runtime = json!({"g3": {"objective": "New"}});
        let goals = current_goals(&authored, &durable, &runtime);
        assert_eq!(goals["g1"]["objective"], json!("Do the thing"));
        assert_eq!(goals["g2"]["progress"], json!("50%"));
        assert_eq!(goals["g2"]["status"], json!("active"));
        assert_eq!(goals["g3"]["status"], json!("active"));
    }

    #[test]
    fn record_goal_events_validates() {
        let mut config = json!({});
        let request = json!({"event": {"id": "e1"}, "at": "2024-01-01T00:00:00+00:00", "current_goals": {"g1": {"status": "active"}}});
        record_goal_events(&mut config, &request, &json!({"g1": {"choice": "pursued", "evidence": "did it"}})).unwrap();
        assert_eq!(config["goal_evidence"]["g1"]["choices"]["pursued"], json!(1));
        assert!(record_goal_events(&mut config, &request, &json!({"g1": {"choice": "bogus", "evidence": "x"}})).is_err());
        assert!(record_goal_events(&mut config, &request, &json!({"g1": {"choice": "pursued"}})).is_err());
        assert!(record_goal_events(&mut config, &request, &json!({"newgoal": {"choice": "pursued", "evidence": "x"}})).is_err());
    }

    #[test]
    fn motivations_overlay() {
        let authored = json!({"curiosity": "likes learning", "drive": 40});
        let current = current_motivations(&authored, &json!({"curiosity": {"strength": 80}}));
        assert_eq!(current["curiosity"]["reason"], json!("likes learning"));
        assert_eq!(current["curiosity"]["strength"], json!(80));
        assert_eq!(current["drive"], json!(40)); // un-amended entries stay as authored
    }
}
