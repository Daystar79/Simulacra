//! Stage 5 (port of `golem_stages/affect.py`): affective impulse, the
//! release/pressure integration, salient emotions, and validated
//! willingness/urge signals.

use super::psychology::{bias_state_for, psychology_mode};
use super::{stim_f, TickContext};
use crate::golem::phys;
use crate::{get_f, get_s, i, Json, LoopError, Result};
use serde_json::{json, Map};

const DOPAMINE_ORGASM_PULSE: f64 = 35.0;
const DOPAMINE_MEAL_PULSE_MAX: f64 = 30.0;

pub fn stage_affect(t: &mut TickContext) -> Result<()> {
    t.emotional_intensity =
        phys::clamp_i(25.0 + (0.5 * t.stress as f64) as i64 as f64 + (0.3 * t.arousal as f64) as i64 as f64);
    if t.cognitive_regime == "reactive" {
        t.primary_emotion = "guarded_alert".to_string();
        t.secondary_emotion = "tension".to_string();
        t.impulse = t.involuntary_response.clone();
    } else if t.threat >= 35.0 || t.latent_hit_bonus >= 15 {
        t.primary_emotion = "cool_amusement".to_string();
        t.secondary_emotion = "guarded_recognition".to_string();
        t.impulse = "reframe_and_deflect".to_string();
    } else {
        t.primary_emotion = "warm_amusement".to_string();
        t.secondary_emotion = "poised_curiosity".to_string();
        t.impulse = "lean_in_and_steer".to_string();
    }

    let alarm = t.physical_load.max(t.threat as f64).max(t.unease);
    let reward = t.appraisal_effects.get("delight").and_then(|v| v.as_f64()).unwrap_or(0.0).max(t.interest * 0.5);
    let settling = t.appraisal_effects.get("relief").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let mut release = Map::new();
    release.insert("alarm".to_string(), json!(alarm as i64));
    release.insert("reward".to_string(), json!(reward as i64));
    release.insert("settling".to_string(), json!(settling as i64));
    t.release = release;
    t.prior_release = t.history.get("release_state").and_then(|r| r.as_object()).cloned().unwrap_or_default();
    t.alarm_half_life = phys::APPRAISAL_HALF_LIFE_SECONDS * t.recovery_scale * (1.0 + (t.cortisol - 15.0).max(0.0) / 100.0);
    t.alarm_remaining = 2f64.powf(-t.elapsed_ms / (1000.0 * t.alarm_half_life));
    let mut new_release = Map::new();
    for (key, value) in t.release.clone() {
        let decay = if key == "alarm" { t.alarm_remaining } else { t.remaining_appraisal };
        let prior = t.prior_release.get(&key).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let value = value.as_f64().unwrap_or(0.0);
        new_release.insert(key, json!((value.max(prior * decay)).min(100.0) as i64));
    }
    t.release = new_release;
    // One shared defensive/generative decision drives both the impulse here and
    // the drives in arbitration, so they can never disagree about the turn.
    t.bias_state = bias_state_for(
        t.threat,
        t.latent_hit_bonus,
        t.unease,
        t.stress,
        t.interest,
        t.release["reward"].as_f64().unwrap_or(0.0),
        t.release["settling"].as_f64().unwrap_or(0.0),
        t.attraction,
        &t.active_realm_key,
        &t.realm_hits,
    )
    .to_string();
    t.psychology_mode = psychology_mode(&t.bias_state, &t.cognitive_regime).to_string();
    if let Some(profile) = &t.psychology_profile {
        if t.cognitive_regime != "reactive" {
            // Dormant claims no pull; borrowing the passage impulse for a
            // quiet turn would dress absence of pressure up as growth.
            t.impulse = if t.psychology_mode == "dormant" {
                "no_realm_pull_claimed".to_string()
            } else {
                profile
                    .get(t.psychology_mode.as_str())
                    .and_then(|m| m.get("impulse"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
        }
    }
    t.rules.push(format!("PSYCHOLOGY_MODE:{}", t.psychology_mode));
    let ap = |k: &str| t.appraisal_effects.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let mut pressures = Map::new();
    pressures.insert("fear".to_string(), t.release["alarm"].clone());
    pressures.insert("joy".to_string(), t.release["reward"].clone());
    pressures.insert("relief".to_string(), t.release["settling"].clone());
    pressures.insert("sadness".to_string(), json!(ap("loss")));
    pressures.insert("anger".to_string(), json!(ap("frustration")));
    pressures.insert("anticipation".to_string(), json!(ap("anticipation")));
    pressures.insert("disgust".to_string(), json!(t.disgust));
    pressures.insert("interest".to_string(), json!(t.interest));
    pressures.insert("unease".to_string(), json!(t.unease));
    pressures.insert("uncertainty".to_string(), json!(t.uncertainty));
    for (name, intensity) in t.felt.clone() {
        let v = intensity.as_f64().unwrap_or(0.0);
        let entry = pressures.entry(name).or_insert(json!(0.0));
        *entry = json!(entry.as_f64().unwrap_or(0.0).max(v));
    }
    let mut emotions = Map::new();
    for (name, value) in &pressures {
        let clamped = phys::clamp_i(value.as_f64().unwrap_or(0.0));
        if clamped > 0 {
            emotions.insert(name.clone(), json!(clamped));
        }
    }
    t.emotional_pressures = pressures.clone();
    t.emotions = emotions;
    let mut salient: Vec<(String, f64)> = pressures
        .iter()
        .filter_map(|(k, v)| v.as_f64().map(|n| (k.clone(), n)))
        .filter(|(_, n)| *n >= 40.0)
        .collect();
    salient.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    t.salient = salient.iter().map(|(k, _)| k.clone()).collect();
    if let Some(first) = salient.first() {
        if t.cognitive_regime == "reactive" {
            t.secondary_emotion = first.0.clone();
        } else {
            t.primary_emotion = first.0.clone();
            if salient.len() > 1 {
                t.secondary_emotion = salient[1].0.clone();
            }
        }
        t.emotional_intensity = t.emotional_intensity.max(phys::clamp_i(first.1));
    }

    for key in ["willingness_to_pursue", "willingness_to_be_seen"] {
        if let Some(v) = t.stimulus.get(key) {
            match i(v) {
                Some(n) if (0..=100).contains(&n) => {}
                _ => return Err(LoopError::invalid(format!("{key} must be an integer from 0 to 100"))),
            }
        }
    }
    t.dopamine = t.hormone(
        "dopamine",
        phys::clamp_i(25.0 + 0.5 * t.release["reward"].as_f64().unwrap_or(0.0) + 0.25 * t.interest) as f64,
        "dopamine_half_life_minutes",
        None,
    )?;
    let hunger_relief = t.accumulated_hunger - t.hunger_level;
    let mut meal_pulse = 0.05 * t.food_intake + 0.15 * hunger_relief;
    if t.food_intake > 0.0 {
        meal_pulse = (meal_pulse + 0.3 * stim_f(t, "visceral_comfort", 0.0)).min(DOPAMINE_MEAL_PULSE_MAX);
    }
    let orgasm_pulse = if t.orgasm { DOPAMINE_ORGASM_PULSE } else { 0.0 };
    t.dopamine = (t.dopamine + meal_pulse + orgasm_pulse).min(100.0);
    t.pursuit = get_f(&t.stimulus, "willingness_to_pursue").unwrap_or_else(|| {
        t.interest
            .max(t.release["reward"].as_f64().unwrap_or(0.0))
            .max(t.hunger as f64 * 0.5)
            .max(0.5 * (t.dopamine - 25.0).max(0.0))
    });
    t.urge = t.stimulus.get("urge").cloned();
    if let Some(urge) = &t.urge {
        let action = get_s(urge, "action").unwrap_or("");
        let strength = i(&urge.get("strength").cloned().unwrap_or(Json::Null));
        if action.trim().is_empty() || !matches!(strength, Some(n) if (0..=100).contains(&n)) {
            return Err(LoopError::invalid("urge requires an action and an integer strength from 0 to 100"));
        }
        if t.cognitive_regime != "reactive" && strength.unwrap_or(0) > 0 {
            t.impulse = action.trim().to_string();
        }
    }
    Ok(())
}
