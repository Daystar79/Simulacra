//! One shared foreground focus per character (port of
//! `golem_loop_modules/focus.py`, Simulacra@4ffa0a6). Work and feelings live
//! separately.

use crate::{arr, get_s, Json, LoopError, Result};
use serde_json::{json, Map};

pub const GUIDANCE: &str = "You can attend to one thing at a time. Keep your focus by omitting focus, send one listed ID to redirect it, or send null to let it go. Changing focus does not stop the other things you are doing.";

pub const SENSE_LABELS: &[(&str, &str)] = &[
    ("sight", "What you see"),
    ("hearing", "What you hear"),
    ("touch", "What you feel against your skin"),
    ("smell", "What you smell"),
    ("taste", "What you taste"),
];

fn activity_target(activity: &Json) -> Json {
    json!({"id": format!("activity:{}", get_s(activity, "id").unwrap_or("")), "label": get_s(activity, "kind").unwrap_or("").replace('_', " ")})
}

fn sense_label(sense: &str) -> &'static str {
    SENSE_LABELS.iter().find(|(k, _)| *k == sense).map(|(_, v)| *v).unwrap_or("What you perceive")
}

fn event_label(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "incoming" => "The person who spoke",
        "world" => "What changed around you",
        "plan" => "The commitment that came due",
        "daylight" => "The note left for you",
        _ => return None,
    })
}

/// Build request["attention"] from the current focus, available targets, and
/// any bodily capture; shifts config["foreground_focus"] on a capture.
pub fn prepare(config: &mut Json, request: &mut Json, actions: &[Json]) {
    if get_s(&request["tick"]["next_history"], "activity") == Some("sleeping") {
        if let Some(obj) = config.as_object_mut() {
            obj.remove("foreground_focus");
        }
        return;
    }
    // Insertion order is the packet order (serde_json preserve_order), the
    // same salience order Python's dict emits.
    let mut options: Map<String, Json> = Map::new();
    let current = config.get("foreground_focus").cloned();
    let body = &request["tick"]["psychosomatic_snapshot"]["autonomic_state"];
    let meta = &request["tick"]["golem_meta"];
    if let Some(activity) = request.get("activity").filter(|a| a.is_object()) {
        if !activity.as_object().unwrap().is_empty() {
            let item = activity_target(activity);
            if let Some(id) = get_s(&item, "id") {
                options.insert(id.to_string(), item);
            }
        }
    }
    if let Some(senses) = meta.get("senses").and_then(|s| s.as_object()) {
        for perception in senses.keys() {
            let key = format!("body:{perception}");
            options.insert(key.clone(), json!({"id": key, "label": sense_label(perception)}));
        }
    }
    if body.get("physical_pain").and_then(|p| p.as_f64()).unwrap_or(0.0) >= 5.0 {
        options.insert("body:pain".to_string(), json!({"id": "body:pain", "label": "Physical pain"}));
    }
    if ["freeze", "brace"].contains(&get_s(body, "involuntary_response").unwrap_or("")) {
        options.insert(
            "body:reflex".to_string(),
            json!({"id": "body:reflex", "label": "Your body's protective reflex"}),
        );
    }
    let event = &request["event"];
    if let Some(label) = get_s(event, "kind").and_then(event_label) {
        let key = format!("event:{}", get_s(event, "id").unwrap_or(""));
        options.insert(key.clone(), json!({"id": key, "label": label}));
    }
    // Python: `for action in [*actions, *([result] if result else [])]` —
    // outstanding actions first, then the event's own world result.
    let mut tool_actions: Vec<&Json> = actions.iter().collect();
    if let Some(result) = event.get("world_result") {
        tool_actions.push(result);
    }
    for action in tool_actions {
        let key = format!("tool:{}", get_s(action, "action_id").unwrap_or(""));
        options.insert(key.clone(), json!({"id": key, "label": format!("Work with {}", get_s(action, "tool").unwrap_or(""))}));
    }
    if let Some(goals) = request.get("current_goals").and_then(|g| g.as_object()) {
        for (key, goal) in goals {
            if goal.get("status").and_then(|s| s.as_str()).unwrap_or("active") == "active" {
                if let Some(objective) = get_s(goal, "objective") {
                    let id = format!("goal:{key}");
                    options.insert(id.clone(), json!({"id": id, "label": objective.chars().take(180).collect::<String>()}));
                }
            }
        }
    }
    if let Some(drives) = request.get("behavior_context").and_then(|b| b.get("drives")) {
        for target in arr(&drives.get("curiosity").cloned().unwrap_or(Json::Array(vec![]))) {
            if let (Some(id), Some(label)) = (get_s(target, "target"), get_s(target, "label")) {
                options.entry(id.to_string()).or_insert_with(|| json!({"id": id, "label": label.chars().take(180).collect::<String>()}));
            }
        }
    }

    let mut current = current;
    if let Some(cur) = &current {
        let id = get_s(cur, "id").unwrap_or("");
        if !options.contains_key(id) {
            if id.starts_with("body:") || id.starts_with("activity:") || id.starts_with("goal:") || id.starts_with("book:") {
                if let Some(obj) = config.as_object_mut() {
                    obj.remove("foreground_focus");
                }
                current = None;
            } else {
                options.insert(id.to_string(), json!({"id": id, "label": get_s(cur, "label").unwrap_or("")}));
            }
        }
    }

    let capture = meta.get("attention_capture").cloned();
    let shifted = capture.as_ref().map(|c| current.as_ref().map(|cur| get_s(c, "id") != get_s(cur, "id")).unwrap_or(true)).unwrap_or(false);
    if let Some(capture) = &capture {
        let id = get_s(capture, "id").unwrap_or("").to_string();
        options.insert(id, capture.clone());
    }
    if shifted {
        if let Some(capture) = &capture {
            let mut entry = capture.as_object().cloned().unwrap_or_default();
            entry.insert("since".to_string(), request.get("at").cloned().unwrap_or(Json::Null));
            if let Some(obj) = config.as_object_mut() {
                obj.insert("foreground_focus".to_string(), Json::Object(entry));
            }
        }
    }
    let current_after = config.get("foreground_focus").cloned();
    if !options.is_empty() || current_after.is_some() {
        let mut available: Vec<Json> = Vec::new();
        if let Some(cur) = &current_after {
            if let Some(item) = options.get(get_s(cur, "id").unwrap_or("")) {
                available.push(item.clone());
            }
        }
        for (id, item) in &options {
            if current_after.as_ref().map(|c| get_s(c, "id") == Some(id.as_str())).unwrap_or(false) {
                continue;
            }
            available.push(item.clone());
        }
        available.truncate(24);
        let mut attention = Map::new();
        attention.insert("current".to_string(), current_after.clone().unwrap_or(Json::Null));
        attention.insert("available".to_string(), Json::Array(available));
        attention.insert("guidance".to_string(), json!(GUIDANCE));
        if shifted {
            if let Some(capture) = &capture {
                attention.insert("what_drew_your_attention".to_string(), json!(get_s(capture, "label").unwrap_or("")));
            }
            if let Some(cur) = &current {
                attention.insert("what_you_were_attending_to".to_string(), json!(get_s(cur, "label").unwrap_or("")));
            }
        }
        request.as_object_mut().unwrap().insert("attention".to_string(), Json::Object(attention));
    }
}

pub fn reading_has_attention(request: &Json, decision: &Json) -> bool {
    if request.get("attention_after_body_tick").is_some() {
        return false;
    }
    let current = request.get("attention").and_then(|a| a.get("current")).and_then(|c| c.get("id")).and_then(|v| v.as_str()).map(|s| s.to_string());
    if current.is_none() && !decision.as_object().map(|o| o.contains_key("focus")).unwrap_or(false) {
        // Existing readers can resolve passages without selecting a focus.
        return true;
    }
    let selected: Option<&str> = if decision.as_object().map(|o| o.contains_key("focus")).unwrap_or(false) {
        decision.get("focus").and_then(|f| f.as_str())
    } else {
        current.as_deref()
    };
    let activity_id = request.get("activity").and_then(|a| a.get("id")).and_then(|v| v.as_str()).unwrap_or("");
    let book_id = request.get("reading").and_then(|r| r.get("book")).and_then(|v| v.as_str()).unwrap_or("");
    selected == Some(format!("activity:{activity_id}").as_str()) || selected == Some(format!("book:{book_id}").as_str())
}

/// Apply the character's selection once, or a bodily event reported after
/// preparation. Returns true when the focus changed.
pub fn resolve(config: &mut Json, request: &Json, decision: &Json, active: Option<&Json>) -> Result<bool> {
    let current = config.get("foreground_focus").cloned();
    let mut target: Option<Json> = current.clone();
    if decision.as_object().map(|o| o.contains_key("focus")).unwrap_or(false) {
        let requested = decision.get("focus").cloned().unwrap_or(Json::Null);
        if requested.is_null() {
            target = None;
        } else {
            let requested_id = requested.as_str().unwrap_or("").to_string();
            let available_default = Json::Array(vec![]);
            let choices_json = request.get("attention").and_then(|a| a.get("available")).unwrap_or(&available_default);
            let choices = arr(choices_json);
            target = choices.iter().find(|item| get_s(item, "id") == Some(requested_id.as_str())).cloned();
            // Starting an activity and attending to it can be the same decision.
            if let Some(active) = active {
                if requested_id == format!("activity:{}", get_s(active, "id").unwrap_or("")) {
                    target = Some(activity_target(active));
                }
            }
            let target_id = target.as_ref().and_then(|t| t.get("id").cloned());
            if target_id.is_none() {
                return Err(LoopError::invalid("Use one focus ID from attention.available, the activity you started, or null"));
            }
            if requested_id.starts_with("activity:") {
                let active_id = active.and_then(|a| a.get("id")).and_then(|v| v.as_str()).unwrap_or("");
                if active.is_none() || target_id.as_ref().and_then(|v| v.as_str()) != Some(format!("activity:{active_id}").as_str()) {
                    return Err(LoopError::invalid("Choose a focus that is still available after the activity change"));
                }
            }
        }
    } else if let Some(cur) = &current {
        let id = get_s(cur, "id").unwrap_or("");
        if id.starts_with("activity:") {
            let active_id = active.and_then(|a| a.get("id")).and_then(|v| v.as_str()).unwrap_or("");
            if active.is_none() || id != format!("activity:{active_id}") {
                target = None;
            }
        }
    }

    if let Some(after) = request.get("attention_after_body_tick") {
        target = Some(after.clone());
    }
    if get_s(&config["history"], "activity") == Some("sleeping") {
        target = None;
    }

    if target.is_none() {
        let had = current.is_some();
        if let Some(obj) = config.as_object_mut() {
            obj.remove("foreground_focus");
        }
        return Ok(had);
    }
    let target = target.unwrap();
    if current.as_ref().and_then(|c| c.get("id").cloned()) == target.get("id").cloned() {
        return Ok(false);
    }
    let mut entry = target.as_object().cloned().unwrap_or_default();
    entry.insert("since".to_string(), request.get("at").cloned().unwrap_or(Json::Null));
    if let Some(obj) = config.as_object_mut() {
        obj.insert("foreground_focus".to_string(), Json::Object(entry));
    }
    Ok(true)
}

/// Golem's bodily pull on foreground attention (port of `golem_focus.py`).
pub fn attention_capture(t: &crate::stages::TickContext) -> Option<Json> {
    if t.activity == "sleeping" {
        return None;
    }
    const SUDDEN_PERCEPTION: f64 = 65.0;
    const SUDDEN_PAIN: f64 = 45.0;
    const PAIN_INCREASE: f64 = 25.0;
    let sudden_cue = |sense: &str| -> &'static str {
        match sense {
            "sight" => "A sudden sight",
            "hearing" => "A sudden sound",
            "touch" => "A sudden contact",
            "smell" => "A sudden smell",
            "taste" => "A sudden taste",
            _ => "A sudden sensation",
        }
    };
    let mut candidates: Vec<(f64, Json)> = Vec::new();
    let previous_senses = t.history.get("senses").cloned().unwrap_or(Json::Object(Map::new()));
    let stimulus_senses = t.stimulus.get("senses").cloned().unwrap_or(Json::Object(Map::new()));
    for (sense, perceived) in &t.sensory_perception {
        if stimulus_senses.get(sense).is_none() {
            continue;
        }
        let intensity = perceived.get("intensity").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let origin = perceived.get("provenance").cloned().unwrap_or(Json::Null);
        let prior = previous_senses.get(sense).cloned().unwrap_or(Json::Object(Map::new()));
        let sustained = prior.get("sustained").and_then(|v| v.as_bool()).unwrap_or(false);
        if intensity < SUDDEN_PERCEPTION || (sustained && origin == prior.get("provenance").cloned().unwrap_or(Json::Null)) {
            continue;
        }
        candidates.push((intensity, json!({"id": format!("body:{sense}"), "label": sudden_cue(sense)})));
    }
    let previous_pain = t.history.get("physical_pain").and_then(|v| v.as_f64()).unwrap_or(t.pain_baseline);
    let pain_stimulated = t.stimulus.get("physical_pain").is_some() || t.stimulus.get("pain").is_some();
    if pain_stimulated && t.physical_pain_level >= SUDDEN_PAIN && t.physical_pain_level - previous_pain >= PAIN_INCREASE {
        candidates.push((t.physical_pain_level, json!({"id": "body:pain", "label": "Sudden physical pain"})));
    }
    if let Some(best) = candidates.into_iter().max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)) {
        return Some(best.1);
    }
    if t.involuntary_response != "none" && Some(t.involuntary_response.as_str()) != t.history.get("attention_reflex").and_then(|v| v.as_str()) {
        return Some(json!({"id": "body:reflex", "label": "Your body's immediate protective reflex"}));
    }
    None
}
