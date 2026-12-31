//! Golem's persistent readings for boredom and object-bound curiosity
//! (port of `golem_loop_modules/drives.py`, Simulacra@4ffa0a6).

use crate::projection::guidance::cue_band;
use crate::stages::psychology::py_round;
use crate::projection::text::message_text;
use crate::{arr, get_b, get_f, get_s, Json};
use serde_json::{json, Map};
use simulacra_memory::recall::content_terms;

pub const BOREDOM_PER_HOUR: f64 = 6.0;
pub const CURIOSITY_RESTING_LEVEL: f64 = 8.0;
pub const CURIOSITY_HALF_LIFE_HOURS: f64 = 14.0 * 24.0;
pub const CURIOSITY_CUE_GAIN: f64 = 12.0;
pub const TARGET_LIMIT: usize = 24;

/// Update autonomy drives once per prepared event and expose the awake
/// readings on behavior_context.drives.
pub fn advance(config: &mut Json, request: &mut Json, snapshot: &Json, observations: Option<Vec<String>>) {
    let previous = config.get("autonomy_drives").cloned().unwrap_or(Json::Object(Map::new()));
    let history = &config["history"];
    let activity = request.get("activity").cloned().unwrap_or(Json::Object(Map::new()));
    // Python: `bool(activity and ...)` — an absent or empty activity is falsy.
    let activity_present = !activity.is_null() && !activity.as_object().map(|o| o.is_empty()).unwrap_or(false);
    let elapsed = (get_f(&request["tick"]["golem_meta"], "elapsed_ms").unwrap_or(0.0) / 3_600_000.0).min(24.0);
    let awake = get_s(history, "activity") == Some("awake");
    let holding_attention = activity_present
        && get_f(&history["appraisal_effects"], "interest").unwrap_or(0.0) >= 40.0;
    let seen_prev: Vec<String> = arr(&previous.get("observations").cloned().unwrap_or(Json::Array(vec![])))
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    let observations = observations.unwrap_or_default();
    let new_observations: Vec<&String> = observations.iter().filter(|item| !seen_prev.contains(item)).collect();
    let mut seen = seen_prev.clone();
    seen.extend(observations.iter().cloned());
    let mut dedup: Vec<String> = Vec::new();
    for item in seen {
        if !dedup.contains(&item) {
            dedup.push(item);
        }
    }
    dedup.truncate(32);
    let books_default = Json::Array(vec![]);
    let books_json = request.get("reading_shelf").and_then(|s| s.get("books")).unwrap_or(&books_default);
    let books = arr(books_json);
    let mut bookmarks: Map<String, Json> = Map::new();
    for book in books {
        if let (Some(id), Some(next)) = (get_s(book, "id"), book.get("next_chunk").cloned()) {
            bookmarks.insert(id.to_string(), next);
        }
    }
    let last_bookmarks: Map<String, Json> = previous
        .get("bookmarks")
        .and_then(|b| b.as_object())
        .cloned()
        .unwrap_or_default();
    let new_passage = bookmarks
        .iter()
        .any(|(book_id, position)| position.as_f64().unwrap_or(0.0) > last_bookmarks.get(book_id).and_then(|v| v.as_f64()).unwrap_or(position.as_f64().unwrap_or(0.0)));
    let results_default = Json::Array(vec![]);
    let world_results_json = config.get("world_results").unwrap_or(&results_default);
    let world_results = arr(world_results_json);
    let last_result = world_results
        .iter()
        .rev()
        .find(|result| get_s(result, "status") == Some("completed"))
        .and_then(|result| result.get("action_id").and_then(|v| v.as_str()).map(String::from));
    let previous_last = previous.get("last_result").and_then(|v| v.as_str()).map(String::from);
    let new_result = last_result.is_some() && last_result != previous_last;
    let novel = !new_observations.is_empty() || new_passage || new_result;
    let mut boredom = previous.get("boredom").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let focus = json!([activity.get("id").cloned().unwrap_or(Json::Null), activity.get("kind").cloned().unwrap_or(Json::Null)]);
    if awake {
        if novel || holding_attention {
            boredom -= 12.0 * elapsed + if novel { 8.0 } else { 0.0 };
        } else {
            let repeated = activity_present && previous.get("activity") == Some(&focus);
            boredom += BOREDOM_PER_HOUR * elapsed * if repeated { 1.5 } else { 1.0 };
        }
    }
    boredom = boredom.clamp(0.0, 100.0);

    let mut candidates: Vec<(String, String, &str, Option<Json>, String)> = Vec::new();
    for book in books {
        if get_b(book, "finished") == Some(true) {
            continue;
        }
        if let (Some(id), Some(title)) = (get_s(book, "id"), get_s(book, "title")) {
            candidates.push((
                format!("book:{id}"),
                title.to_string(),
                "read",
                book.get("next_chunk").cloned(),
                id.to_string(),
            ));
        }
    }
    if let Some(goals) = request.get("current_goals").and_then(|g| g.as_object()) {
        for (goal_id, goal) in goals {
            if goal.get("status").and_then(|s| s.as_str()).unwrap_or("active") == "active" {
                if let Some(objective) = get_s(goal, "objective") {
                    candidates.push((format!("goal:{goal_id}"), objective.to_string(), "investigate", None, goal_id.clone()));
                }
            }
        }
    }
    let prior_targets = previous.get("targets").cloned().unwrap_or(Json::Object(Map::new()));
    let event = &request["event"];
    let mut cue_parts = vec![message_text(event), get_s(event, "topic").unwrap_or("").to_string()];
    cue_parts.extend(new_observations.iter().map(|s| s.as_str().to_string()));
    let cues = content_terms(&cue_parts.join(" "));
    let mut targets = Map::new();
    for (target_id, label, branch, progress, source_id) in candidates.into_iter().take(TARGET_LIMIT) {
        let prior = prior_targets.get(&target_id).cloned();
        // Goals carry no progress (None); the stored target holds JSON null.
        // Normalize both sides so null compares equal to None (Python's
        // `prior["progress"] != progress` is None != None => False).
        let progress_json = progress.clone().unwrap_or(Json::Null);
        let mut level = match &prior {
            None => 20.0,
            Some(p) => {
                if p.get("progress").cloned().unwrap_or(Json::Null) != progress_json {
                    CURIOSITY_RESTING_LEVEL.max(p.get("level").and_then(|v| v.as_f64()).unwrap_or(0.0) - 15.0)
                } else {
                    let mut level = p.get("level").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    if awake {
                        level = CURIOSITY_RESTING_LEVEL + (level - CURIOSITY_RESTING_LEVEL) * 2f64.powf(-elapsed / CURIOSITY_HALF_LIFE_HOURS);
                    }
                    level
                }
            }
        };
        if awake && cues.intersection(&content_terms(&label)).next().is_some() {
            level += CURIOSITY_CUE_GAIN;
        }
        level = level.min(100.0);
        targets.insert(
            target_id,
            json!({"label": label, "branch": branch, "source": source_id, "progress": progress.unwrap_or(Json::Null), "level": level}),
        );
    }
    let mut drives_state = Map::new();
    drives_state.insert("boredom".to_string(), json!(boredom));
    drives_state.insert("targets".to_string(), Json::Object(targets.clone()));
    drives_state.insert("observations".to_string(), Json::Array(dedup.into_iter().map(Json::String).collect()));
    drives_state.insert("activity".to_string(), focus);
    drives_state.insert("bookmarks".to_string(), Json::Object(bookmarks));
    drives_state.insert("last_result".to_string(), last_result.map(Json::String).unwrap_or(Json::Null));
    if let Some(obj) = config.as_object_mut() {
        obj.insert("autonomy_drives".to_string(), Json::Object(drives_state));
    }
    if get_s(&snapshot["autonomic_state"], "activity") != Some("sleeping") {
        let band = cue_band(&json!(boredom)).unwrap_or("quiet").to_string();
        let mut boredom_entry = Map::new();
        boredom_entry.insert("level".to_string(), json!(py_round(boredom * 10.0) / 10.0));
        boredom_entry.insert("band".to_string(), json!(band));
        if ["present", "strong"].contains(&band.as_str()) {
            boredom_entry.insert(
                "opportunity".to_string(),
                json!("Consider an available change of activity if you want one."),
            );
        }
        let mut curiosity = Vec::new();
        for (key, item) in &targets {
            curiosity.push(json!({
                "target": key,
                "label": item["label"],
                "branch": item["branch"],
                "source": item["source"],
                "level": py_round(item["level"].as_f64().unwrap_or(0.0) * 10.0) / 10.0,
                "band": json!(cue_band(&item["level"])),
            }));
        }
        let drives = json!({"boredom": Json::Object(boredom_entry), "curiosity": curiosity});
        if let Some(bc) = request.get("behavior_context").and_then(|b| b.as_object()).cloned() {
            let mut bc = bc;
            bc.insert("drives".to_string(), drives);
            request.as_object_mut().unwrap().insert("behavior_context".to_string(), Json::Object(bc));
        }
    }
}
