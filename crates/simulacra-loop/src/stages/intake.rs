//! Stage 1 (port of `golem_stages/intake.py`): validate the stimulus, advance
//! appraisal decay and felt emotions, and recover pain and emotional distress.

use super::{hist_f, stim_f, stim_i, TickContext};
use crate::golem::phys;
use crate::{get_s, i, s, Json, LoopError, Result};
use serde_json::{json, Map};

/// The event clock (golem_time.event_clock): elapsed-time computation.
pub fn event_clock(stimulus: &Json, history: &Json) -> Result<(f64, Map<String, Json>)> {
    let previous = get_s(history, "last_event_at");
    if stimulus.get("event_at").is_some() {
        if stimulus.get("elapsed_ms").is_some() {
            return Err(LoopError::invalid("event_at cannot be combined with explicit elapsed time"));
        }
        let current = crate::parse_event_time(&stimulus["event_at"])?;
        let elapsed_ms = match previous {
            Some(p) => (current - crate::parse_event_time_str(p)?).num_milliseconds() as f64,
            None => 0.0,
        };
        if elapsed_ms < 0.0 {
            return Err(LoopError::invalid("event_at is earlier than the last processed event"));
        }
        let mut clock = Map::new();
        clock.insert("last_event_at".to_string(), json!(crate::py_isoformat(current)));
        clock.insert(
            "event_sequence".to_string(),
            json!(history.get("event_sequence").and_then(|v| v.as_i64()).unwrap_or(0) + 1),
        );
        return Ok((elapsed_ms, clock));
    }
    if previous.is_some() {
        return Err(LoopError::invalid("event_at is required when continuing timestamped history"));
    }
    if let Some(ms) = crate::get_f(stimulus, "elapsed_ms") {
        return Ok((ms, Map::new()));
    }
    Ok((0.0, Map::new()))
}

pub fn stage_intake(t: &mut TickContext) -> Result<()> {
    t.rules = vec![];
    t.stimulus_warnings = vec![];
    let hist_id = get_s(&t.history, "character_id");
    let state_id = get_s(&t.state, "character_id").unwrap_or("");
    if let Some(h) = hist_id {
        if h != state_id {
            return Err(LoopError::invalid("Character ID mismatch in carried history"));
        }
    }
    t.threat = phys::clamp_i(stim_f(t, "threat_level", 10.0)) as f64;
    t.social_p = phys::clamp_i(stim_f(t, "social_pressure", 20.0)) as f64;
    t.physical_pain_tolerance = t.state.get("physical_pain_tolerance").and_then(|v| v.as_f64()).unwrap_or(50.0);
    t.emotional_distress_tolerance = t.state.get("emotional_distress_tolerance").and_then(|v| v.as_f64()).unwrap_or(50.0);
    t.realm_hits = t.stimulus.get("realm_hits").cloned().unwrap_or(Json::Object(Map::new()));
    // No context in the stimulus means none (Python None), not an implicit
    // broadcast (Simulacra e29e2b7).
    t.context = get_s(&t.stimulus, "context").unwrap_or("").to_string();
    t.target = get_s(&t.stimulus, "caller_or_target").unwrap_or("caller").to_string();
    t.bond = t
        .state
        .get("relational_baselines")
        .and_then(|b| b.get(&t.target))
        .and_then(|b| b.as_object())
        .cloned()
        .unwrap_or_default();
    t.event_label = get_s(&t.stimulus, "event_label").unwrap_or("tick_01").to_string();
    let (elapsed_ms, clock_state) = event_clock(&t.stimulus, &t.history)?;
    if !elapsed_ms.is_finite() {
        return Err(LoopError::invalid("Elapsed scene time must be finite"));
    }
    t.elapsed_ms = elapsed_ms.max(0.0);
    t.clock_state = clock_state;
    t.elapsed_minutes = t.elapsed_ms / 60_000.0;
    t.appraisal = t.stimulus.get("appraisal").and_then(|a| a.as_object()).cloned().unwrap_or_default();
    if t.appraisal.iter().any(|(k, v)| {
        !phys::APPRAISAL_SIGNALS.contains(&k.as_str()) || !matches!(i(v), Some(n) if (0..=100).contains(&n))
    }) {
        return Err(LoopError::invalid("Appraisal must map known signals to integer scores from 0 to 100"));
    }
    t.prior_appraisal_effects = t
        .history
        .get("appraisal_effects")
        .and_then(|a| a.as_object())
        .cloned()
        .unwrap_or_default();
    let elapsed_seconds = t.elapsed_ms / 1000.0;
    t.remaining_appraisal = 2f64.powf(-elapsed_seconds / phys::APPRAISAL_HALF_LIFE_SECONDS);
    let half_lives = phys::appraisal_half_lives();
    let mut appraisal_effects = Map::new();
    for signal in phys::APPRAISAL_SIGNALS {
        let prior = t.prior_appraisal_effects.get(signal).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let half_life = half_lives[signal].as_f64().unwrap_or(phys::APPRAISAL_HALF_LIFE_SECONDS);
        let current = t.appraisal.get(signal).and_then(|v| v.as_f64()).unwrap_or(0.0);
        appraisal_effects.insert(signal.to_string(), json!(current.max(prior * 2f64.powf(-elapsed_seconds / half_life))));
    }
    t.appraisal_effects = appraisal_effects;
    let felt_half_lives = phys::felt_emotion_half_lives();
    let mut felt = Map::new();
    if let Some(hist_felt) = t.history.get("felt_emotions").and_then(|f| f.as_object()) {
        for (name, intensity) in hist_felt {
            let Some(intensity) = intensity.as_f64() else { continue };
            let half_life = felt_half_lives.get(name).and_then(|v| v.as_f64()).unwrap_or(phys::APPRAISAL_HALF_LIFE_SECONDS);
            let remaining = intensity * 2f64.powf(-elapsed_seconds / half_life);
            if remaining >= 0.5 {
                felt.insert(name.clone(), json!(remaining));
            }
        }
    }
    t.felt = felt;
    t.updates = t.stimulus.get("emotions").cloned().unwrap_or(Json::Object(Map::new()));
    let Some(updates) = t.updates.as_object().cloned() else {
        return Err(LoopError::invalid("emotions must map names to intensity scores"));
    };
    for (name, intensity) in updates {
        if name.trim().is_empty() || name.trim() != name {
            return Err(LoopError::invalid("emotion names must be nonempty text without surrounding whitespace"));
        }
        match i(&intensity) {
            Some(n) if (0..=100).contains(&n) => {
                if n > 0 {
                    t.felt.insert(name, json!(n));
                } else {
                    t.felt.remove(&name);
                }
            }
            _ => return Err(LoopError::invalid("emotion intensity must be an integer from 0 to 100")),
        }
    }
    t.interest = t.appraisal_effects["interest"].as_f64().unwrap_or(0.0);
    t.attraction = t.appraisal_effects["attraction"].as_f64().unwrap_or(0.0);
    t.disgust = t.appraisal_effects["disgust"].as_f64().unwrap_or(0.0);
    t.unease = t.appraisal_effects["unease"].as_f64().unwrap_or(0.0);
    t.uncertainty = t.appraisal_effects["uncertainty"].as_f64().unwrap_or(0.0);
    t.visceral_revulsion = phys::clamp_i(t.disgust);
    t.pain_baseline = t.state.get("physical_pain_baseline").and_then(|v| v.as_f64()).unwrap_or(0.0);
    t.distress_baseline = t.state.get("emotional_distress_baseline").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let pain_stim = stim_f(t, "physical_pain", stim_f(t, "pain", 0.0));
    t.physical_pain_level = phys::recover_distress(
        hist_f(t, "physical_pain", t.pain_baseline),
        t.pain_baseline,
        phys::clamp_i(pain_stim) as f64,
        t.elapsed_minutes,
        phys::PHYSICAL_PAIN_HALF_LIFE_MINUTES,
    );
    t.emotional_distress_level = phys::recover_distress(
        hist_f(t, "emotional_distress", t.distress_baseline),
        t.distress_baseline,
        phys::clamp_i(stim_f(t, "emotional_distress", 0.0)) as f64,
        t.elapsed_minutes,
        phys::EMOTIONAL_DISTRESS_HALF_LIFE_MINUTES,
    );
    t.physical_pain = phys::clamp_i(t.physical_pain_level);
    t.emotional_distress = phys::clamp_i(t.emotional_distress_level);
    for name in ["musculoskeletal_soreness", "ocular_fatigue", "headache"] {
        let level = phys::recover_distress(
            hist_f(t, name, 0.0),
            0.0,
            phys::clamp_i(stim_f(t, name, 0.0)) as f64,
            t.elapsed_minutes,
            phys::SOMATIC_DISCOMFORT_HALF_LIFE_MINUTES,
        );
        match name {
            "musculoskeletal_soreness" => {
                t.musculoskeletal_soreness_level = level;
                t.musculoskeletal_soreness = phys::clamp_i(level);
            }
            "ocular_fatigue" => {
                t.ocular_fatigue_level = level;
                t.ocular_fatigue = phys::clamp_i(level);
            }
            _ => {
                t.headache_level = level;
                t.headache = phys::clamp_i(level);
            }
        }
    }
    let _ = stim_i(t, "unused", 0); // keep helper import used
    let _ = s(&Json::Null);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stages::*;
    use serde_json::json;

    #[test]
    fn event_clock_rules() {
        let (ms, clock) = event_clock(
            &json!({"event_at": "2024-01-01T00:01:00+00:00"}),
            &json!({"last_event_at": "2024-01-01T00:00:00+00:00"}),
        )
        .unwrap();
        assert_eq!(ms, 60_000.0);
        assert_eq!(clock["event_sequence"], json!(1));
        assert!(event_clock(&json!({"event_at": "2024-01-01T00:01:00+00:00", "elapsed_ms": 5}), &json!({})).is_err());
        assert!(event_clock(&json!({}), &json!({"last_event_at": "2024-01-01T00:00:00+00:00"})).is_err());
        assert!(event_clock(&json!({"event_at": "2023-12-31T00:00:00+00:00"}), &json!({"last_event_at": "2024-01-01T00:00:00+00:00"})).is_err());
        let (ms, clock) = event_clock(&json!({"elapsed_ms": 500}), &json!({})).unwrap();
        assert_eq!(ms, 500.0);
        assert!(clock.is_empty());
    }
}
