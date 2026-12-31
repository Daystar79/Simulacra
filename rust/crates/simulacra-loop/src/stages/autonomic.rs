//! Stage 3 (port of `golem_stages/autonomic.py`): the autonomic and polyvagal
//! core — realm hits, loads, activation, stress, cortisol, dual-circuit regime.

use super::{hist_f, TickContext};
use crate::golem::phys;
use crate::{get, Json, Result};
use serde_json::json;

pub fn stage_autonomic(t: &mut TickContext) -> Result<()> {
    t.latent_hit_bonus = 0;
    if let Some(weights) = t.state.get("latent_weights").and_then(|w| w.as_object()) {
        let realm_hits = t.realm_hits.as_object().cloned().unwrap_or_default();
        let mut keys: Vec<&String> = weights.keys().collect();
        keys.sort();
        for rk in keys {
            let clean_rk = rk.replace("Realm_", "");
            if let Some(hit) = realm_hits.get(&clean_rk).and_then(|v| v.as_f64()) {
                let weight = weights[rk].as_f64().unwrap_or(0.0);
                t.latent_hit_bonus += (hit * (weight / 100.0)) as i64;
                t.rules.push(format!("LATENT_REALM_HIT:{clean_rk}"));
            }
        }
    }
    let effective_pain_tolerance = phys::clamp_i(t.physical_pain_tolerance + 0.5 * (t.endorphins - 15.0)) as f64;
    t.physical_load = (t.physical_pain_level
        + t.musculoskeletal_soreness_level
        + t.ocular_fatigue_level
        + t.headache_level)
        * (150.0 - effective_pain_tolerance)
        / 100.0;
    t.emotional_load = t.emotional_distress_level * (150.0 - t.emotional_distress_tolerance) / 100.0;
    t.distress_load = t.physical_load + t.emotional_load;
    t.appraisal_activation = 0.25 * t.interest + 0.25 * t.disgust + 0.20 * t.unease;
    t.resting_activation = match t.activity.as_str() {
        "sleeping" => 5.0,
        "resting" => 15.0,
        _ => 25.0,
    };
    t.social_load = t
        .felt
        .get("vulnerability")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .max(t.felt.get("protectiveness").and_then(|v| v.as_f64()).unwrap_or(0.0));
    t.phasic_load = 0.4 * t.threat
        + 0.3 * t.social_p
        + 0.25 * t.latent_hit_bonus as f64
        + 0.35 * t.exertion as f64
        + t.exposure_load
        + 0.5 * t.distress_load
        + t.appraisal_activation
        + 0.2 * t.social_load;
    let adrenaline_target = phys::clamp_i(8.0 + t.adrenergic_gain * 0.7 * (t.phasic_load - 20.0).max(0.0)) as f64;
    t.adrenaline = t.hormone(
        "adrenaline",
        adrenaline_target,
        "adrenaline_decay_half_life_minutes",
        Some("adrenaline_rise_half_life_minutes"),
    )?;
    if !t.clock_state.is_empty() {
        let resting = phys::hormone_resting_levels()["adrenaline"].as_f64().unwrap_or(8.0);
        let previous_target = t
            .history
            .get("hormone_targets")
            .and_then(|h| h.get("adrenaline"))
            .and_then(|v| v.as_f64())
            .unwrap_or(resting);
        t.adrenaline = (t.adrenaline + 0.5 * (adrenaline_target - previous_target).max(0.0)).min(100.0);
    }
    let touch = t.sensory_perception.get("touch").cloned().unwrap_or(Json::Object(serde_json::Map::new()));
    let sustained_comfort = if t
        .sensory_history
        .get("touch")
        .and_then(|tt| tt.get("sustained"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        t.touch_comfort
    } else {
        0.0
    };
    let comfort = t.social_comfort.max(sustained_comfort);
    t.oxytocin = t.hormone(
        "oxytocin",
        phys::clamp_i(15.0 + 0.7 * comfort + 0.2 * (t.interest - 40.0).max(0.0)) as f64,
        "oxytocin_half_life_minutes",
        None,
    )?;
    if get(&touch, "new_contact").and_then(|v| v.as_bool()).unwrap_or(false) {
        let pulse = 0.5 * (t.touch_comfort - t.social_comfort).max(0.0);
        t.oxytocin = (t.oxytocin + pulse).min(100.0);
    }
    t.serotonin = t.hormone(
        "serotonin",
        phys::clamp_i(
            50.0 + 0.3 * t.social_comfort - 0.4 * (t.distress_load - 30.0).max(0.0) - 0.3 * (t.threat - 40.0).max(0.0),
        ) as f64,
        "serotonin_half_life_minutes",
        None,
    )?;
    t.vasopressin = t.hormone(
        "vasopressin",
        phys::clamp_i(0.45 * t.threat + 0.3 * t.latent_hit_bonus as f64) as f64,
        "vasopressin_half_life_minutes",
        None,
    )?;
    t.activation_target = phys::clamp_i(t.resting_activation + t.adrenergic_gain * t.phasic_load) as f64;
    t.prior_activation = hist_f(t, "arousal", t.activation_target);
    t.activation = t.activation_target
        + (t.prior_activation - t.activation_target).max(0.0)
            * 2f64.powf(-t.elapsed_minutes / (phys::ACTIVATION_RECOVERY_MINUTES * t.recovery_scale));
    t.activation = t.activation.max(70.0 * t.peak_pulse);
    t.arousal = phys::clamp_i(t.activation);
    let flexibility = t.state.get("flexibility").and_then(|v| v.as_f64()).unwrap_or(0.0);
    t.baseline_stress = (10.0
        + (0.55 * t.threat) as i64 as f64
        + (0.2 * t.social_p) as i64 as f64
        + (0.35 * t.latent_hit_bonus as f64) as i64 as f64
        - (0.15 * flexibility) as i64 as f64) as i64;
    t.exhaustion_load = (t.fatigue_load - 40.0).max(0.0) * 0.2 + 0.2 * t.melatonin;
    t.appraisal_stress = 0.40 * t.disgust + 0.35 * t.unease + 0.15 * t.uncertainty;
    t.stress = phys::clamp_i(
        t.baseline_stress as f64
            + t.distress_load
            + 0.15 * t.hunger_level
            + t.exposure_load
            + t.exhaustion_load
            + t.appraisal_stress
            - 0.15 * (t.oxytocin - 20.0).max(0.0),
    );
    if t.physical_pain == 100 {
        t.activation = 100.0;
        t.arousal = 100;
        t.stress = 100;
        t.rules.push("ACUTE_PHYSICAL_PAIN_OVERLOAD".to_string());
    }
    t.cortisol = t.hormone(
        "cortisol",
        phys::clamp_i(15.0 + t.adrenergic_gain * 0.75 * t.stress as f64) as f64,
        "cortisol_decay_half_life_minutes",
        Some("cortisol_rise_half_life_minutes"),
    )?;
    // Adrenaline and general activation can rise during exertion or enjoyment.
    // A hormone spike amplifies an existing load before it can invoke the bypass.
    t.autonomic_surge = t.stress >= 75 || t.threat >= 80.0 || (t.stress >= 40 && t.adrenaline >= 70.0);

    t.involuntary_response = "none".to_string();
    // Serotonin shifts the stress threshold for the bypass.
    let serotonin_gate = 0.1 * (t.serotonin - 50.0);
    if t.stress as f64 >= 70.0 + serotonin_gate
        || t.autonomic_surge
        || (t.time_pressure == "split_second" && t.stress >= 55)
    {
        t.cognitive_regime = "reactive".to_string();
        t.pressure_band = "reactive".to_string();
        t.polyvagal_mode = if t.fatigue_load >= 75.0 { "dorsal_freeze" } else { "sympathetic_mobilized" }.to_string();
        t.involuntary_response = if t.polyvagal_mode == "dorsal_freeze" { "freeze" } else { "brace" }.to_string();
        t.rules.push("DUAL_CIRCUIT_REACTIVE_BYPASS".to_string());
        if t.time_pressure == "split_second" && (t.stress as f64) < 70.0 + serotonin_gate && !t.autonomic_surge {
            t.rules.push("SPLIT_SECOND_REACTIVE_TIP".to_string());
        }
    } else {
        t.cognitive_regime = "deliberative".to_string();
        // Intermediate band: still the deliberative circuit, but constrained.
        if t.stress >= 40 {
            t.pressure_band = "constrained".to_string();
            t.rules.push("PRESSURE_BAND:CONSTRAINED".to_string());
        } else {
            t.pressure_band = "open".to_string();
        }
        t.polyvagal_mode = "ventral_grounded".to_string();
        t.rules.push("DUAL_CIRCUIT_DELIBERATIVE".to_string());
    }
    let _ = json!(0);
    Ok(())
}
