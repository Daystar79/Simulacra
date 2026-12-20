//! Port of `golem_cards.py`: character card hydration, defaults, and the
//! durable-log overlay that produces the read-only state consumed by a tick.

use super::phys::{arousal_regions, canon_adult as phys_canon_adult, card_age, clamp_i, physiology_calibration, somatic_profile};
use super::somatic::sensory_sensitivity;
use simulacra_goals::goal_evolution as goals;
use crate::{arr, get_s, s, Json, LoopError, Result};
use serde_json::{json, Map};
use std::collections::BTreeSet;
use std::path::Path;

/// Only persist defaults that are character-neutral or already used by the runtime.
pub fn card_defaults() -> Json {
    json!({
        "biological_sex": "unspecified", "somatic_baselines": {}, "arousal_regions": null,
        "pleasure_sources": [], "physical_pleasure_sources": [], "sexual_pleasure_sources": [],
        "age": 0, "canon_adult": false, "physical_pain_baseline": 0,
        "emotional_distress_baseline": 0, "physical_pain_tolerance": 50,
        "emotional_distress_tolerance": 50, "sexual_drive_baseline": 50,
        "physiology_calibration": Json::Object(super::phys::default_physiology_calibration()),
        "active_focus": "Realm X — The Return", "defense_posture_default": "none",
        "social_facade_default": "cool_politeness", "default_somatic_alignment": "",
        "cognitive_bias": "", "cognitive_gift": "", "excluded_cues": [],
        "transformation_weights": {"latent_anchors": {}, "bias_strength": 60, "somatic_flexibility": 40},
        "voice": {"conversational_stance": ""}, "skills": [], "relationships": [],
        "motivations": {}, "incentives": {}, "goals": {},
    })
}

/// selected_card: pick one card from a pack or single-card file.
/// Returns (card, location) where location is ("characters", key) for packs.
pub fn selected_card(data: &Json, slug: Option<&str>) -> Result<(Json, Vec<String>)> {
    let Some(data_obj) = data.as_object() else {
        return Err(LoopError::invalid("Character card must be a YAML mapping"));
    };
    if let Some(cards) = data_obj.get("characters").and_then(|c| c.as_object()) {
        let key = slug.map(|s| s.to_string()).or_else(|| cards.keys().next().cloned());
        let Some(key) = key else {
            return Err(LoopError::invalid("Character pack has no characters"));
        };
        let card = cards.get(&key).ok_or_else(|| {
            LoopError::invalid(format!("Slug '{key}' not found; available: {:?}", cards.keys().collect::<Vec<_>>()))
        })?;
        if !card.is_object() {
            return Err(LoopError::invalid("Selected character card must be a YAML mapping"));
        }
        return Ok((card.clone(), vec!["characters".to_string(), key]));
    }
    Ok((data.clone(), vec![]))
}

/// load_character: read a character without modifying its card during a live wake.
pub fn load_character(card_path: &Path, slug: Option<&str>) -> Result<Json> {
    let source = std::fs::read_to_string(card_path)?;
    let data: Json = serde_yaml::from_str(&source)?;
    let (card, _) = selected_card(&data, slug)?;
    Ok(card)
}

/// canon_adult over a card (re-exported for the loop facade).
pub fn canon_adult(card: &Json) -> bool {
    phys_canon_adult(card)
}

/// overlay_durable: overlay the durable character state (database row or YAML
/// log) onto the hydrated card, producing the read-only tick state.
pub fn overlay_durable(card: &Json, durable: Option<&Json>, goal_changes: Option<&Json>) -> Result<Json> {
    let log_data = durable.cloned().unwrap_or(Json::Object(Map::new()));
    let weights = card.get("transformation_weights").cloned().unwrap_or(Json::Object(Map::new()));
    let voice = card.get("voice").cloned().unwrap_or(Json::Object(Map::new()));
    let name_fallback = get_s(card, "call_name")
        .or_else(|| get_s(card, "name"))
        .unwrap_or("unknown")
        .to_lowercase();
    let empty_obj = Json::Object(Map::new());
    let mut state = Map::new();
    state.insert(
        "character_id".to_string(),
        json!(get_s(card, "character_id").map(|s| s.to_string()).unwrap_or(name_fallback)),
    );
    state.insert(
        "canon_adult".to_string(),
        json!(card.get("canon_adult").and_then(|v| v.as_bool()).unwrap_or(false)),
    );
    state.insert("age".to_string(), json!(card_age(card)));
    state.insert("sexual_drive_baseline".to_string(), json!(clamp_i(card.get("sexual_drive_baseline").and_then(|v| v.as_f64()).unwrap_or(50.0))));
    state.insert("physical_pain_tolerance".to_string(), json!(clamp_i(card.get("physical_pain_tolerance").and_then(|v| v.as_f64()).unwrap_or(50.0))));
    state.insert("emotional_distress_tolerance".to_string(), json!(clamp_i(card.get("emotional_distress_tolerance").and_then(|v| v.as_f64()).unwrap_or(50.0))));
    state.insert("physical_pain_baseline".to_string(), json!(clamp_i(card.get("physical_pain_baseline").and_then(|v| v.as_f64()).unwrap_or(0.0))));
    state.insert("emotional_distress_baseline".to_string(), json!(clamp_i(card.get("emotional_distress_baseline").and_then(|v| v.as_f64()).unwrap_or(0.0))));
    state.insert("active_focus".to_string(), json!(get_s(card, "active_focus").unwrap_or("Realm X — The Return")));
    state.insert(
        "latent_weights".to_string(),
        weights.get("latent_anchors").cloned().unwrap_or(empty_obj.clone()),
    );
    state.insert("bias_strength".to_string(), json!(weights.get("bias_strength").and_then(|v| v.as_i64()).unwrap_or(60)));
    state.insert("flexibility".to_string(), json!(weights.get("somatic_flexibility").and_then(|v| v.as_i64()).unwrap_or(40)));
    state.insert("defense_posture".to_string(), json!(get_s(card, "defense_posture_default").unwrap_or("none")));
    state.insert("social_facade".to_string(), json!(get_s(card, "social_facade_default").unwrap_or("cool_politeness")));
    state.insert("default_somatic".to_string(), json!(get_s(card, "default_somatic_alignment").unwrap_or("")));
    state.insert("cognitive_bias".to_string(), json!(get_s(card, "cognitive_bias").unwrap_or("")));
    state.insert("cognitive_gift".to_string(), json!(get_s(card, "cognitive_gift").unwrap_or("")));
    for key in ["subconscious_visceral_truth", "conscious_rationalization"] {
        if let Some(v) = card.get(key) {
            if !v.is_null() {
                state.insert(key.to_string(), v.clone());
            }
        }
    }
    if let Some(v) = card.get("broadcast_persona") {
        state.insert("broadcast_persona".to_string(), v.clone());
    }
    state.insert(
        "conversational_stance".to_string(),
        json!(get_s(&voice, "conversational_stance").unwrap_or("")),
    );
    let excluded: BTreeSet<String> = arr(&card.get("excluded_cues").cloned().unwrap_or(Json::Array(vec![])))
        .iter()
        .filter_map(|c| s(c).map(|x| x.to_string()))
        .collect();
    state.insert("excluded_cues".to_string(), json!(excluded.into_iter().collect::<Vec<_>>()));
    state.insert("skills".to_string(), card.get("skills").cloned().unwrap_or(Json::Array(vec![])));
    state.insert("physiology_calibration".to_string(), Json::Object(physiology_calibration(card)?));
    state.insert("somatic_profile".to_string(), Json::Object(somatic_profile(card)?));
    state.insert("sensory_sensitivity".to_string(), Json::Object(sensory_sensitivity(card)?));
    state.insert("arousal_regions".to_string(), json!(arousal_regions(card)?));
    let snap = log_data.get("snapshot").cloned().unwrap_or(empty_obj.clone());
    if let Some(af) = get_s(&snap, "active_focus") {
        state.insert("active_focus".to_string(), json!(af));
    }
    if let Some(lw) = snap.get("latent_weights") {
        state.insert("latent_weights".to_string(), lw.clone());
    }
    if let Some(bs) = snap.get("bias_strength") {
        state.insert("bias_strength".to_string(), bs.clone());
    }
    if let Some(f) = snap.get("flexibility") {
        state.insert("flexibility".to_string(), f.clone());
    }
    if let Some(dp) = get_s(&snap, "defense_posture") {
        state.insert("defense_posture".to_string(), json!(dp));
    }
    if let Some(sf) = get_s(&snap, "social_facade") {
        state.insert("social_facade".to_string(), json!(sf));
    }
    if let Some(ds) = get_s(&snap, "default_somatic") {
        state.insert("default_somatic".to_string(), json!(ds));
    }
    if let Some(cid) = get_s(&log_data, "character_id") {
        state.insert("character_id".to_string(), json!(cid));
    }
    let skills_map = log_data.get("skills").cloned().unwrap_or(empty_obj.clone());
    if let Some(active) = skills_map.get("active") {
        state.insert("skills".to_string(), active.clone());
    }
    state.insert("memories".to_string(), log_data.get("memories").cloned().unwrap_or(empty_obj.clone()));
    state.insert(
        "relational_baselines".to_string(),
        log_data.get("relational_baselines").cloned().unwrap_or(empty_obj.clone()),
    );
    state.insert(
        "current_goals".to_string(),
        goals::current_goals(
            &card.get("goals").cloned().unwrap_or(empty_obj.clone()),
            &log_data.get("goal_updates").cloned().unwrap_or(empty_obj.clone()),
            &goal_changes.cloned().unwrap_or(empty_obj),
        ),
    );
    Ok(Json::Object(state))
}

/// overlay_log: hydrate from a legacy YAML log file (one-shot CLI and migration).
pub fn overlay_log(card: &Json, log_path: Option<&Path>, goal_changes: Option<&Json>) -> Result<(Json, Option<Json>)> {
    match log_path {
        Some(p) if p.is_file() => {
            let log_data: Json = serde_yaml::from_str(&std::fs::read_to_string(p)?)?;
            let log_data = if log_data.is_null() { Json::Object(Map::new()) } else { log_data };
            if let Some(cid) = get_s(card, "character_id") {
                if let Some(log_cid) = get_s(&log_data, "character_id") {
                    if log_cid != cid {
                        return Err(LoopError::invalid("Character ID mismatch between card and durable log"));
                    }
                }
            }
            let state = overlay_durable(card, Some(&log_data), goal_changes)?;
            Ok((state, Some(log_data)))
        }
        _ => Ok((overlay_durable(card, None, goal_changes)?, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selected_card_pack_and_single() {
        let pack = json!({"characters": {"ava": {"name": "Ava"}, "bo": {"name": "Bo"}}});
        let (card, loc) = selected_card(&pack, Some("bo")).unwrap();
        assert_eq!(card["name"], json!("Bo"));
        assert_eq!(loc, vec!["characters".to_string(), "bo".to_string()]);
        assert!(selected_card(&pack, Some("zz")).is_err());
        let single = json!({"name": "Solo"});
        let (card, loc) = selected_card(&single, None).unwrap();
        assert_eq!(card["name"], json!("Solo"));
        assert!(loc.is_empty());
    }

    #[test]
    fn overlay_durable_builds_state() {
        let card = json!({
            "character_id": "ava", "name": "Ava", "age": 25, "canon_adult": true,
            "biological_sex": "female", "active_focus": "Realm II — Work",
            "goals": {"g1": "Finish the report"},
        });
        let durable = json!({"character_id": "ava", "goal_updates": {"g1": {"progress": "half"}}});
        let state = overlay_durable(&card, Some(&durable), None).unwrap();
        assert_eq!(state["character_id"], json!("ava"));
        assert_eq!(state["current_goals"]["g1"]["progress"], json!("half"));
        assert_eq!(state["current_goals"]["g1"]["objective"], json!("Finish the report"));
        assert_eq!(state["active_focus"], json!("Realm II — Work"));
        assert_eq!(state["somatic_profile"]["estradiol"], json!(65));
    }

    #[test]
    fn overlay_log_rejects_id_mismatch() {
        let dir = std::env::temp_dir().join(format!("simulacra-loop-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log_path = dir.join("log.yaml");
        std::fs::write(&log_path, "character_id: someone_else\n").unwrap();
        let card = json!({"character_id": "ava"});
        assert!(overlay_log(&card, Some(&log_path), None).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
