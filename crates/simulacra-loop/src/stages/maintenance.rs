//! Stage 2 (port of `golem_stages/maintenance.py`): calibration-gated body
//! maintenance — hunger, sensory exposures, pleasure carryover, post-peak
//! recovery state, fatigue, sleep debt, and exhaustion.

use super::{hist_f, hist_s, stim_f, stim_i, TickContext};
use crate::golem::{phys, somatic};
use crate::{get_f, get_s, i, Json, LoopError, Result};
use serde_json::{json, Map};

pub fn stage_maintenance(t: &mut TickContext) -> Result<()> {
    let mut calibration = phys::default_physiology_calibration();
    if let Some(state_cal) = t.state.get("physiology_calibration").and_then(|c| c.as_object()) {
        for (k, v) in state_cal {
            calibration.insert(k.clone(), v.clone());
        }
    }
    t.calibration = calibration;
    t.activity = get_s(&t.stimulus, "activity")
        .map(|a| a.to_string())
        .unwrap_or_else(|| hist_s(t, "activity", "awake"));
    if !["awake", "resting", "sleeping"].contains(&t.activity.as_str()) {
        return Err(LoopError::invalid("Activity must be awake, resting, or sleeping"));
    }
    let mut provenance = Map::new();
    provenance.insert("source".to_string(), json!(t.sensory_source));
    if t.stimulus.get("event_label").is_some() {
        provenance.insert("event_id".to_string(), json!(t.event_label));
    }
    if let Some(at) = t.clock_state.get("last_event_at") {
        provenance.insert("at".to_string(), at.clone());
    }
    let (sensory_history, sensory_perception, flavor, sensory_memory_cues) = somatic::advance_senses(
        &t.stimulus.get("senses").cloned().unwrap_or(Json::Object(Map::new())),
        &t.history.get("senses").cloned().unwrap_or(Json::Object(Map::new())),
        t.elapsed_ms / 1000.0,
        &t.state.get("sensory_sensitivity").cloned().unwrap_or(Json::Object(Map::new())),
        &Json::Object(provenance),
        t.activity == "sleeping",
    )?;
    t.sensory_history = sensory_history.as_object().cloned().unwrap_or_default();
    t.sensory_perception = sensory_perception.as_object().cloned().unwrap_or_default();
    t.flavor = flavor;
    t.sensory_memory_cues = sensory_memory_cues;
    t.touch_comfort = 0.0;
    let touch = t.sensory_perception.get("touch").cloned().unwrap_or(Json::Object(Map::new()));
    if get_s(&touch, "contact") == Some("person") {
        let intensity = get_f(&touch, "intensity").unwrap_or(0.0);
        let new_contact = touch.get("new_contact").and_then(|v| v.as_bool()).unwrap_or(false);
        let quality = get_s(&touch, "quality");
        let safety = t.bond.get("emotional_safety").or_else(|| t.bond.get("trust")).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mild = matches!(quality, Some("gentle") | Some("warmth")) || (quality == Some("pressure") && intensity <= 35.0);
        let gain = if mild && safety >= 35.0 && t.threat < 35.0 { safety / 100.0 } else { 0.0 };
        let carried_gain = t
            .history
            .get("senses")
            .and_then(|s| s.get("touch"))
            .and_then(|tt| tt.get("comfort_gain"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let effective_gain = if new_contact { gain } else { carried_gain };
        if let Some(touch_trace) = t.sensory_history.get_mut("touch").and_then(|v| v.as_object_mut()) {
            touch_trace.insert("comfort_gain".to_string(), json!(effective_gain));
        }
        if t.threat < 35.0 {
            t.touch_comfort = intensity * effective_gain;
        }
    }
    let previous_activity = hist_s(t, "activity", "awake");
    let at = t.clock_state.get("last_event_at").and_then(|v| v.as_str()).map(|x| x.to_string());
    let interval_activity = if at.is_some() { previous_activity.clone() } else { t.activity.clone() };
    let mut wake_clock = Map::new();
    for key in ["last_wake_at", "last_wake_event_id"] {
        if let Some(v) = t.history.get(key) {
            wake_clock.insert(key.to_string(), v.clone());
        }
    }
    if let Some(at) = &at {
        if previous_activity == "sleeping" && t.activity != "sleeping" {
            wake_clock.insert("last_wake_at".to_string(), json!(at));
            wake_clock.insert("last_wake_event_id".to_string(), json!(t.event_label));
        }
    }
    if let Some(at) = &at {
        if let Some(last_wake) = wake_clock.get("last_wake_at").and_then(|v| v.as_str()) {
            let elapsed = crate::parse_event_time_str(at)? - crate::parse_event_time_str(last_wake)?;
            wake_clock.insert("hours_since_wake".to_string(), json!((elapsed.num_seconds().max(0) as f64) / 3600.0));
        }
    }
    t.wake_clock = wake_clock;
    t.minutes_asleep = 0.0;
    if t.activity == "sleeping" && interval_activity == "sleeping" {
        t.minutes_asleep = hist_f(t, "minutes_asleep", 0.0) + t.elapsed_minutes;
    }
    let max_hours = t.calibration["max_elapsed_hours_per_tick"].as_f64().unwrap_or(12.0);
    t.elapsed_hours = (t.elapsed_minutes / 60.0).min(max_hours);
    t.hunger_rate = if interval_activity == "sleeping" {
        t.calibration["hunger_sleeping_per_hour"].as_f64().unwrap_or(2.0)
    } else {
        t.calibration["hunger_awake_per_hour"].as_f64().unwrap_or(4.0)
    };
    t.accumulated_hunger = (hist_f(t, "hunger", 0.0) + t.hunger_rate * t.elapsed_hours).min(100.0);
    t.food_intake = phys::clamp_i(stim_f(t, "food_intake", 0.0)) as f64;
    t.hunger_level = (t.accumulated_hunger - t.food_intake).max(0.0);
    t.hunger = phys::clamp_i(t.hunger_level);

    t.exposure_history = Map::new();
    t.exposure_state = Map::new();
    t.exposure_feels = vec![];
    t.exposure_load = 0.0;
    for (factor, label, half_life_seconds, stress_weight, immediate_onset) in phys::exposure_responses() {
        let exposure_key = format!("{factor}_exposure");
        let discomfort_key = format!("{factor}_discomfort");
        let exposure = phys::clamp_i(stim_f(t, &exposure_key, hist_f(t, &exposure_key, 0.0))) as f64;
        let previous_discomfort = hist_f(t, &discomfort_key, 0.0);
        let remaining = 2f64.powf(-t.elapsed_ms / (1000.0 * half_life_seconds));
        let mut level = exposure + (previous_discomfort - exposure) * remaining;
        if immediate_onset {
            level = exposure.max(level);
        }
        let discomfort = phys::clamp_i(level) as f64;
        t.exposure_history.insert(exposure_key.clone(), json!(exposure));
        t.exposure_history.insert(discomfort_key.clone(), json!(level));
        t.exposure_state.insert(exposure_key, json!(exposure));
        t.exposure_state.insert(discomfort_key, json!(discomfort));
        t.exposure_load += stress_weight * level;
        if discomfort > 0.0 {
            t.exposure_feels.push(format!("{label}: {discomfort}/100."));
        }
    }

    let thermal_delta = t.stimulus.get("thermal_contact").cloned().unwrap_or(Json::Null);
    let thermal_delta = match i(&thermal_delta) {
        Some(n) if (-100..=100).contains(&n) => n,
        _ => {
            t.stimulus_warnings
                .push(format!("thermal_contact ignored: must be an integer delta from -100 to 100, got {thermal_delta}"));
            0
        }
    };
    t.thermal_delta = thermal_delta;
    let heat = t.exposure_state.get("heat_discomfort").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let cold = t.exposure_state.get("cold_discomfort").and_then(|v| v.as_f64()).unwrap_or(0.0);
    t.thermal_target = phys::clamp_i(phys::THERMAL_BASELINE + 0.3 * heat - 0.3 * cold) as f64;
    t.thermal_remaining = 2f64.powf(-t.elapsed_minutes / phys::THERMAL_HALF_LIFE_MINUTES);
    t.previous_temperature = hist_f(t, "body_temperature", phys::THERMAL_BASELINE);
    t.body_temperature_level =
        t.thermal_target + (t.previous_temperature + thermal_delta as f64 - t.thermal_target) * t.thermal_remaining;
    t.body_temperature = phys::clamp_i(t.body_temperature_level);

    t.response_time_ms = stim_i(t, "response_time_ms", 2000);
    t.time_pressure = get_s(&t.stimulus, "time_pressure")
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            if t.response_time_ms <= 800 {
                "split_second".to_string()
            } else if t.response_time_ms >= 2500 {
                "deliberate".to_string()
            } else {
                "normal".to_string()
            }
        });

    t.profile = t
        .state
        .get("somatic_profile")
        .and_then(|p| p.as_object())
        .cloned()
        .unwrap_or_else(phys::somatic_baselines);
    let testosterone = t.profile.get("testosterone").and_then(|v| v.as_f64()).unwrap_or(50.0);
    let estradiol = t.profile.get("estradiol").and_then(|v| v.as_f64()).unwrap_or(50.0);
    t.adrenergic_gain = 1.0 + (testosterone - estradiol) / 500.0;
    t.recovery_scale = 1.0 + (estradiol - 50.0) / 250.0;
    t.adult_eligible = phys::canon_adult(&t.state);
    t.remaining_pleasure = 2f64.powf(-t.elapsed_minutes / phys::PLEASURE_HALF_LIFE_MINUTES);
    t.physical_pleasure = phys::felt_pleasure(&t.stimulus, &t.history, "physical_pleasure", t.remaining_pleasure)?;
    for channel in phys::PLEASURE_SUBCHANNELS {
        let value = phys::felt_pleasure(&t.stimulus, &t.history, channel, t.remaining_pleasure)?;
        match channel {
            "social_comfort" => t.social_comfort = value,
            "playful_stimulation" => t.playful_stimulation = value,
            _ => t.visceral_comfort = value,
        }
    }
    t.tactile_contact = phys::felt_pleasure(&t.stimulus, &t.history, "tactile_contact", t.remaining_pleasure)?;
    if t.sensory_history.contains_key("touch") || t.stimulus.get("senses").and_then(|s| s.get("touch")).is_some() {
        let sensed = t
            .sensory_perception
            .get("touch")
            .and_then(|v| v.get("intensity"))
            .and_then(|v| v.as_f64())
            .or_else(|| {
                t.sensory_history
                    .get("touch")
                    .and_then(|v| v.get("level"))
                    .and_then(|v| v.as_f64())
            })
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        t.tactile_contact = t.tactile_contact.max(sensed);
    }
    t.sexual_pleasure = if t.adult_eligible {
        phys::felt_pleasure(&t.stimulus, &t.history, "sexual_pleasure", t.remaining_pleasure)?
    } else {
        0.0
    };
    t.orgasm = false;
    t.recovery_minutes_left = 0.0;
    t.recovery_fraction = 0.0;
    t.peak_pulse = 0.0;
    t.recovery_duration = hist_f(t, "orgasm_recovery_duration", 0.0);
    if t.adult_eligible {
        t.recovery_minutes_left = (hist_f(t, "orgasm_recovery_minutes_left", 0.0) - t.elapsed_minutes).max(0.0);
        t.threshold = t.calibration["orgasm_threshold"].as_f64().unwrap_or(85.0);
        t.orgasm = t.recovery_minutes_left == 0.0
            && t.stimulus.get("sexual_pleasure").is_some()
            && hist_f(t, "sexual_pleasure", 0.0) < t.threshold
            && t.sexual_pleasure >= t.threshold;
        if t.orgasm {
            t.recovery_duration =
                t.calibration["orgasm_recovery_minutes"].as_f64().unwrap_or(10.0) * (1.0 + (testosterone - estradiol) / 125.0);
            if !t.recovery_duration.is_finite() || t.recovery_duration <= 0.0 {
                return Err(LoopError::invalid("Effective orgasm recovery interval must be finite and positive"));
            }
            t.recovery_minutes_left = t.recovery_duration;
            t.rules.push("ORGASM_THRESHOLD_CROSSED".to_string());
        }
        if t.recovery_minutes_left > 0.0 {
            t.recovery_fraction = t.recovery_minutes_left / t.recovery_duration;
            t.peak_pulse = (1.0 - (t.recovery_duration - t.recovery_minutes_left) / 0.5).max(0.0);
        }
    }
    t.exertion = if t.activity == "awake" {
        phys::clamp_i(stim_f(t, "exertion", hist_f(t, "exertion", 0.0)))
    } else {
        0
    };
    if interval_activity == "sleeping" {
        t.fatigue_rate = -t.calibration["fatigue_sleep_recovery_per_hour"].as_f64().unwrap_or(5.0);
        t.sleep_debt_rate = -t.calibration["sleep_debt_sleep_recovery_per_hour"].as_f64().unwrap_or(5.7);
    } else if interval_activity == "resting" {
        t.fatigue_rate = -t.calibration["fatigue_resting_recovery_per_hour"].as_f64().unwrap_or(2.0);
        t.sleep_debt_rate = t.calibration["sleep_debt_resting_per_hour"].as_f64().unwrap_or(0.5);
    } else {
        let interval_exertion = if t.activity == "awake" {
            t.exertion as f64
        } else {
            phys::clamp_i(hist_f(t, "exertion", 0.0)) as f64
        };
        t.fatigue_rate = t.calibration["fatigue_awake_per_hour"].as_f64().unwrap_or(0.8)
            + t.calibration["fatigue_exertion_per_hour"].as_f64().unwrap_or(0.04) * interval_exertion * t.adrenergic_gain;
        t.sleep_debt_rate = t.calibration["sleep_debt_awake_per_hour"].as_f64().unwrap_or(2.5);
    }
    t.previous_fatigue = hist_f(t, "last_fatigue", 15.0);
    t.previous_sleep_debt = hist_f(t, "sleep_debt", 0.0);
    t.fatigue_level = (t.previous_fatigue + t.fatigue_rate * t.elapsed_hours).clamp(0.0, 100.0);
    t.sleep_debt_level = (t.previous_sleep_debt + t.sleep_debt_rate * t.elapsed_hours).clamp(0.0, 100.0);
    if t.orgasm {
        t.fatigue_level = (t.fatigue_level
            + ((4.0 + 8.0 * phys::clamp_i(t.sexual_pleasure) as f64 / 100.0) * t.adrenergic_gain).round())
        .min(100.0);
    }
    t.fatigue = phys::clamp_i(t.fatigue_level);
    t.sleep_debt = phys::clamp_i(t.sleep_debt_level);
    t.fatigue_load = t.fatigue_level.max(t.sleep_debt_level);
    let onset = t.calibration["exhaustion_onset_load"].as_f64().unwrap_or(45.0);
    t.exhaustion = phys::clamp_i((t.fatigue_load - onset) * 2.5);
    let endorphin_target =
        phys::clamp_i(15.0 + 0.35 * t.physical_pleasure + 0.25 * t.exertion as f64 + 0.2 * t.physical_pain_level) as f64;
    t.endorphins = t.hormone("endorphins", endorphin_target, "endorphin_half_life_minutes", None)?;
    let wake_hours = t.wake_clock.get("hours_since_wake").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let melatonin_target =
        phys::clamp_i(0.75 * t.sleep_debt_level + 0.25 * phys::clamp_i(wake_hours / 16.0 * 100.0) as f64) as f64;
    t.melatonin = t.hormone("melatonin", melatonin_target, "melatonin_half_life_minutes", None)?;
    t.recent_cues = t
        .history
        .get("recent_cues")
        .and_then(|c| c.as_array())
        .map(|a| a.iter().filter_map(|c| c.as_str().map(|x| x.to_string())).collect())
        .unwrap_or_default();
    Ok(())
}
