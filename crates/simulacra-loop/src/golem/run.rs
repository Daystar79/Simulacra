//! `run_golem` orchestration and `finalize_tick` (port of `golem.py`).

use super::phys;
use crate::stages::{self, TickContext};
use simulacra_memory::golem_memory as memory;
use crate::{get_s, s, Json, Result};
use serde_json::{json, Map};
use std::collections::BTreeSet;

/// Orchestrate a deterministic tick. Older hosts may still pass realm_data
/// (ignored; the snapshot carries its own context).
pub fn run_golem(
    state: &Json, stimulus: &Json, realm_data: Option<&Json>, history: Option<&Json>, sensory_source: &str,
) -> Result<Json> {
    run_golem_with_psychology(state, stimulus, realm_data, history, sensory_source, None)
}

/// Like [`run_golem`], with an optional psychology catalog. `None` loads
/// the embedded framework catalog; a supplied catalog wins, including an
/// empty one, so hosts can disable the layer explicitly. `realm_data`
/// stays accepted and ignored: a supplied catalog can't smuggle tells back in.
pub fn run_golem_with_psychology(
    state: &Json, stimulus: &Json, realm_data: Option<&Json>, history: Option<&Json>, sensory_source: &str,
    realm_psychology: Option<&Json>,
) -> Result<Json> {
    let _ = realm_data;
    let mut t = TickContext::new(
        state.clone(),
        stimulus.clone(),
        history.cloned().unwrap_or(Json::Object(Map::new())),
    );
    t.sensory_source = sensory_source.to_string();
    t.realm_psychology = stages::psychology::realm_psychology_catalog(realm_psychology);
    stages::stage_intake(&mut t)?;
    stages::stage_maintenance(&mut t)?;
    stages::stage_autonomic(&mut t)?;
    stages::stage_staging(&mut t);
    stages::stage_affect(&mut t)?;
    stages::stage_arbitration(&mut t)?;
    stages::stage_adult(&mut t)?;
    stages::stage_presentation(&mut t)?;
    finalize_tick(&mut t)
}

/// Assemble the tick result: recall memory and conversation intent over the
/// finished snapshot, and build next_history exactly as the original tail.
pub fn finalize_tick(t: &mut TickContext) -> Result<Json> {
    let stimulus_cues = t.stimulus.get("memory_cues").cloned().unwrap_or(Json::Null);
    let mut cue_set = memory::cue_keys(&if stimulus_cues.is_null() { Json::Array(vec![]) } else { stimulus_cues })?;
    for c in &t.sensory_memory_cues {
        cue_set.insert(c.clone());
    }
    let cue_list: Vec<String> = cue_set.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
    let recalled = memory::recall_memories(
        &t.state.get("memories").cloned().unwrap_or(Json::Object(Map::new())),
        &json!(cue_list),
    )?;
    t.recent_inquiries = t
        .history
        .get("recent_inquiries")
        .cloned()
        .unwrap_or(Json::Array(vec![]))
        .as_array()
        .cloned()
        .unwrap_or_default();
    let guarded = t.cognitive_regime == "reactive" || t.stress >= 40;
    // The crate takes parsed [target, topic] string pairs; the tick stores them as JSON.
    let inquiry_pairs: Vec<Vec<String>> = t
        .recent_inquiries
        .iter()
        .filter_map(|p| p.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()))
        .collect();
    let intent = memory::conversation_intent(
        &t.stimulus.get("conversation").cloned().unwrap_or(Json::Object(Map::new())),
        t.interest,
        guarded,
        // Brief delivery only under acute pressure, not mere activation (e29e2b7).
        t.cognitive_regime == "reactive",
        &t.target,
        &inquiry_pairs,
    )?;
    if let Some(intent) = &intent {
        if get_s(intent, "intent") == Some("ask") {
            let mut inquiries = t.recent_inquiries.clone();
            inquiries.push(json!([t.target, get_s(intent, "topic").unwrap_or("").to_lowercase()]));
            let len = inquiries.len();
            t.recent_inquiries = inquiries.into_iter().skip(len.saturating_sub(10)).collect();
        }
    }

    let hormones: Map<String, Json> = phys::HORMONE_NAMES
        .iter()
        .map(|n| {
            let v = match n {
                &"adrenaline" => t.adrenaline,
                &"dopamine" => t.dopamine,
                &"serotonin" => t.serotonin,
                &"oxytocin" => t.oxytocin,
                &"vasopressin" => t.vasopressin,
                &"endorphins" => t.endorphins,
                _ => t.melatonin,
            };
            (n.to_string(), json!(v))
        })
        .collect();
    let mut next_history = Map::new();
    next_history.insert("character_id".to_string(), t.state.get("character_id").cloned().unwrap_or(Json::Null));
    for (k, v) in &t.clock_state {
        next_history.insert(k.clone(), v.clone());
    }
    for (k, v) in &t.wake_clock {
        next_history.insert(k.clone(), v.clone());
    }
    next_history.insert("release_state".to_string(), Json::Object(t.release.clone()));
    next_history.insert("cortisol".to_string(), json!(t.cortisol));
    next_history.insert("hormones".to_string(), Json::Object(hormones));
    next_history.insert("hormone_targets".to_string(), Json::Object(t.hormone_targets.clone()));
    next_history.insert("felt_emotions".to_string(), Json::Object(t.felt.clone()));
    next_history.insert("last_fatigue".to_string(), json!(t.fatigue_level));
    next_history.insert("sleep_debt".to_string(), json!(t.sleep_debt_level));
    next_history.insert("activity".to_string(), json!(t.activity));
    next_history.insert("exertion".to_string(), json!(t.exertion));
    next_history.insert("hunger".to_string(), json!(t.hunger_level));
    for (k, v) in &t.exposure_history {
        next_history.insert(k.clone(), v.clone());
    }
    if !t.sensory_history.is_empty() {
        next_history.insert("senses".to_string(), Json::Object(t.sensory_history.clone()));
    }
    next_history.insert("physical_pain".to_string(), json!(t.physical_pain_level));
    if t.activity != "sleeping" && t.involuntary_response != "none" {
        next_history.insert("attention_reflex".to_string(), json!(t.involuntary_response));
    }
    next_history.insert("emotional_distress".to_string(), json!(t.emotional_distress_level));
    let mut recent_cues = t.recent_cues.clone();
    recent_cues.extend(t.somatic_cues.iter().cloned());
    let keep = recent_cues.len().saturating_sub(10);
    next_history.insert("recent_cues".to_string(), json!(recent_cues.into_iter().skip(keep).collect::<Vec<_>>()));
    next_history.insert("sexual_drive".to_string(), json!(t.drive_level));
    next_history.insert("sexual_excitation".to_string(), json!(t.excitation));
    next_history.insert("sexual_inhibition".to_string(), json!(t.inhibition));
    next_history.insert("minutes_asleep".to_string(), json!(t.minutes_asleep));
    next_history.insert("arousal".to_string(), json!(t.activation));
    next_history.insert("sexual_arousal".to_string(), json!(t.sexual_response));
    next_history.insert("physical_pleasure".to_string(), json!(t.physical_pleasure));
    next_history.insert("social_comfort".to_string(), json!(t.social_comfort));
    next_history.insert("playful_stimulation".to_string(), json!(t.playful_stimulation));
    next_history.insert("visceral_comfort".to_string(), json!(t.visceral_comfort));
    next_history.insert("tactile_contact".to_string(), json!(t.tactile_contact));
    next_history.insert("sexual_pleasure".to_string(), json!(t.sexual_pleasure));
    next_history.insert("body_temperature".to_string(), json!(t.body_temperature_level));
    next_history.insert("musculoskeletal_soreness".to_string(), json!(t.musculoskeletal_soreness_level));
    next_history.insert("ocular_fatigue".to_string(), json!(t.ocular_fatigue_level));
    next_history.insert("headache".to_string(), json!(t.headache_level));
    next_history.insert("orgasm_recovery_minutes_left".to_string(), json!(t.recovery_minutes_left));
    if t.recovery_minutes_left > 0.0 {
        next_history.insert("orgasm_recovery_duration".to_string(), json!(t.recovery_duration));
    }
    next_history.insert("appraisal_effects".to_string(), Json::Object(t.appraisal_effects.clone()));
    if !t.recent_inquiries.is_empty() {
        next_history.insert("recent_inquiries".to_string(), json!(t.recent_inquiries));
    }

    let mut result = Map::new();
    result.insert("psychosomatic_snapshot".to_string(), Json::Object(t.snapshot.clone()));
    let mut meta = Map::new();
    meta.insert("triggered_rules".to_string(), json!(t.rules));
    meta.insert("stimulus_warnings".to_string(), json!(t.stimulus_warnings));
    let mut emitted = t.somatic_cues.clone();
    emitted.extend(t.sensory_cues.iter().cloned());
    meta.insert("emitted_cues".to_string(), json!(emitted));
    if let Some(capture) = crate::focus::attention_capture(t) {
        meta.insert("attention_capture".to_string(), capture);
    }
    if !t.sensory_perception.is_empty() {
        meta.insert("senses".to_string(), Json::Object(t.sensory_perception.clone()));
    }
    if let Some(f) = &t.flavor {
        meta.insert("flavor".to_string(), f.clone());
    }
    if !t.sensory_memory_cues.is_empty() {
        meta.insert("sensory_memory_cues".to_string(), json!(t.sensory_memory_cues));
    }
    meta.insert("pressure_tier".to_string(), json!(t.pressure_tier));
    meta.insert("time_pressure".to_string(), json!(t.time_pressure));
    meta.insert("response_time_ms".to_string(), json!(t.response_time_ms));
    meta.insert("elapsed_ms".to_string(), json!(t.elapsed_ms));
    meta.insert("commit_eligible".to_string(), json!(t.commit_eligible));
    result.insert("golem_meta".to_string(), Json::Object(meta));
    result.insert("next_history".to_string(), Json::Object(next_history));
    if let Some(cg) = t.state.get("current_goals") {
        result.insert("current_goals".to_string(), cg.clone());
    }
    if !recalled.is_empty() {
        result.insert("recalled_memories".to_string(), json!(recalled));
    }
    if let Some(intent) = intent {
        result.insert("conversation_intent".to_string(), intent);
    }
    let _ = s(&Json::Null);
    Ok(Json::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base_state() -> Json {
        json!({
            "character_id": "ava",
            "canon_adult": false,
            "age": 25,
            "active_focus": "Realm X — The Return",
            "latent_weights": {},
            "bias_strength": 60,
            "flexibility": 40,
            "defense_posture": "none",
            "social_facade": "cool_politeness",
            "cognitive_bias": "",
            "cognitive_gift": "",
            "somatic_profile": {"estradiol": 50, "testosterone": 50, "resting_register": 50},
            "sensory_sensitivity": {},
            "arousal_regions": [],
            "physiology_calibration": {},
            "memories": {},
            "relational_baselines": {},
        })
    }

    #[test]
    fn calm_tick_produces_full_snapshot() {
        let result = run_golem(
            &base_state(),
            &json!({"elapsed_ms": 1000, "event_label": "e1", "caller_or_target": "host"}),
            None,
            Some(&json!({})),
            "world_event",
        )
        .unwrap();
        let snap = &result["psychosomatic_snapshot"];
        assert_eq!(snap["character_id"], json!("ava"));
        assert_eq!(snap["autonomic_state"]["cognitive_regime"], json!("deliberative"));
        // With the catalog loaded, the winning drive is one of the Realm's own
        // catalog drives (never the old relabeled realm_*_containment pair).
        let drives = snap["priority_arbitration"]["competing_drives"].as_array().unwrap();
        let winner = snap["priority_arbitration"]["winning_drive"].as_str().unwrap();
        assert!(drives.iter().any(|d| d["drive_name"].as_str() == Some(winner)), "winner is a catalog drive: {winner}");
        assert!(!winner.ends_with("_containment") && winner != "warm_presence_and_intake", "no relabeled generic pair: {winner}");
        assert!(snap.get("psychology").is_some(), "psychology block present with the catalog loaded");
        assert_eq!(snap["relational_vectors"]["host"]["emotional_safety"], json!(0));
        assert!(result["golem_meta"]["triggered_rules"].as_array().unwrap().contains(&json!("DUAL_CIRCUIT_DELIBERATIVE")));
        assert_eq!(result["next_history"]["character_id"], json!("ava"));
        assert_eq!(result["next_history"]["activity"], json!("awake"));
    }

    #[test]
    fn high_threat_tick_goes_reactive() {
        let result = run_golem(
            &base_state(),
            &json!({"elapsed_ms": 1000, "event_label": "e1", "threat_level": 95, "response_time_ms": 500}),
            None,
            Some(&json!({})),
            "world_event",
        )
        .unwrap();
        assert_eq!(result["psychosomatic_snapshot"]["autonomic_state"]["cognitive_regime"], json!("reactive"));
        assert!(result["golem_meta"]["triggered_rules"].as_array().unwrap().contains(&json!("DUAL_CIRCUIT_REACTIVE_BYPASS")));
    }

    #[test]
    fn memory_recall_and_intent_in_tick() {
        let mut state = base_state();
        state["memories"] = json!({"detailed": [{"id": "m1", "summary": "Rain on the roof", "cues": ["rain"]}]});
        let result = run_golem(
            &state,
            &json!({"elapsed_ms": 1000, "event_label": "e1", "memory_cues": ["rain"], "conversation": {"open_topic": "the storm"}}),
            None,
            Some(&json!({})),
            "world_event",
        )
        .unwrap();
        assert_eq!(result["recalled_memories"][0]["id"], json!("m1"));
    }

    #[test]
    fn tick_rejects_bad_appraisal_and_emotions() {
        assert!(run_golem(&base_state(), &json!({"elapsed_ms": 1, "appraisal": {"bogus": 5}}), None, Some(&json!({})), "world_event").is_err());
        assert!(run_golem(&base_state(), &json!({"elapsed_ms": 1, "emotions": {"joy": 50.5}}), None, Some(&json!({})), "world_event").is_err());
        assert!(run_golem(&base_state(), &json!({"elapsed_ms": 1, "emotions": {" padded ": 50}}), None, Some(&json!({})), "world_event").is_err());
    }
}
