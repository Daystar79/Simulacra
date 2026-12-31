//! Adapter over `simulacra-physiology` (port of `golem_physiology.py`).
//!
//! Track A5: the loop no longer carries a private copy of the physiology
//! math. Every item here either re-exports the crate constant/function or
//! converts the loop's `serde_json::Value` shapes to the crate's typed
//! signatures. No computational logic lives in this file.

use crate::{Json, LoopError, Result};
use serde_json::{json, Map, Value};
use simulacra_physiology as phys;
use std::collections::{HashMap, HashSet};

pub use simulacra_physiology::{
    PLEASURE_HALF_LIFE_MINUTES, PHYSICAL_PAIN_HALF_LIFE_MINUTES, EMOTIONAL_DISTRESS_HALF_LIFE_MINUTES,
    SOMATIC_DISCOMFORT_HALF_LIFE_MINUTES, THERMAL_HALF_LIFE_MINUTES, THERMAL_BASELINE,
    ACTIVATION_RECOVERY_MINUTES, SLEEP_PULSE_HALF_LIFE_MINUTES, SCENE_DAY_SECONDS, APPRAISAL_HALF_LIFE_SECONDS,
    HORMONE_NAMES, APPRAISAL_SIGNALS, PLEASURE_SUBCHANNELS,
};

/// The loop passes cards around as `Json`; the crate wants the object view.
fn obj(card: &Json) -> Map<String, Value> {
    card.as_object().cloned().unwrap_or_default()
}

fn invalid(e: phys::PhysiologyError) -> LoopError {
    LoopError::invalid(e.to_string())
}

fn f64_map(src: &HashMap<&'static str, f64>) -> Map<String, Json> {
    src.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
}

pub fn default_physiology_calibration() -> Map<String, Json> {
    f64_map(&phys::DEFAULT_PHYSIOLOGY_CALIBRATION)
}

pub fn hormone_resting_levels() -> Map<String, Json> {
    phys::HORMONE_RESTING_LEVELS
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect()
}

/// (factor, label, half_life_seconds, stress_weight, immediate_onset), in the
/// stable documented order.
pub fn exposure_responses() -> Vec<(&'static str, &'static str, f64, f64, bool)> {
    ["cold", "heat", "noise", "bright_light"]
        .into_iter()
        .map(|k| {
            let e = &phys::EXPOSURE_RESPONSES[k];
            (k, e.label, e.half_life_seconds, e.gain, e.rises_immediately)
        })
        .collect()
}

pub fn appraisal_half_lives() -> Map<String, Json> {
    f64_map(&phys::APPRAISAL_HALF_LIVES)
}

pub fn felt_emotion_half_lives() -> Map<String, Json> {
    f64_map(&phys::FELT_EMOTION_HALF_LIVES)
}

pub fn somatic_baselines() -> Map<String, Json> {
    phys::SOMATIC_BASELINES
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect()
}

pub fn adult_sex_profiles() -> Map<String, Json> {
    phys::ADULT_SEX_PROFILES
        .iter()
        .map(|(k, m)| {
            (
                k.to_string(),
                Json::Object(m.iter().map(|(ik, iv)| (ik.to_string(), json!(iv))).collect()),
            )
        })
        .collect()
}

pub fn genital_response_sites() -> Map<String, Json> {
    phys::GENITAL_RESPONSE_SITE_ORDER
        .into_iter()
        .map(|k| {
            let s = &phys::GENITAL_RESPONSE_SITES[k];
            (k.to_string(), json!([s.sensation, s.offset, s.gain]))
        })
        .collect()
}

pub fn default_arousal_regions() -> Map<String, Json> {
    phys::DEFAULT_AROUSAL_REGIONS
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect()
}

/// 0-100 integer clamp (Python `round` half-to-even, as the crate implements).
pub fn clamp_i(val: f64) -> i64 {
    phys::clamp_default(val)
}

/// Sub-additive summation of parallel 0-100 inputs.
pub fn combine_levels(levels: &[f64]) -> f64 {
    phys::combine_levels(levels)
}

pub fn biological_sex(card: &Json) -> Result<String> {
    phys::biological_sex(&obj(card)).map_err(invalid)
}

pub fn arousal_regions(card: &Json) -> Result<Vec<String>> {
    phys::arousal_regions(&obj(card)).map_err(invalid)
}

/// Unknown or unparseable ages use the existing unknown-age default.
pub fn card_age(card: &Json) -> i64 {
    phys::card_age(&obj(card))
}

pub fn canon_adult(card: &Json) -> bool {
    phys::canon_adult(&obj(card))
}

pub fn somatic_profile(card: &Json) -> Result<Map<String, Json>> {
    let p = phys::somatic_profile(&obj(card)).map_err(invalid)?;
    Ok([
        ("estradiol".to_string(), json!(p.estradiol)),
        ("testosterone".to_string(), json!(p.testosterone)),
        ("resting_register".to_string(), json!(p.resting_register)),
    ]
    .into_iter()
    .collect())
}

pub fn somatic_telemetry(
    profile: &Json, arousal: f64, stress_load: f64, cortisol: f64, exertion: f64, fatigue: f64, warmth: f64,
) -> Json {
    let p = phys::SomaticProfile {
        estradiol: profile.get("estradiol").and_then(|v| v.as_i64()).unwrap_or(50),
        testosterone: profile.get("testosterone").and_then(|v| v.as_i64()).unwrap_or(50),
        resting_register: profile.get("resting_register").and_then(|v| v.as_i64()).unwrap_or(50),
    };
    let t = phys::somatic_telemetry(&p, arousal, stress_load, cortisol, exertion, fatigue, warmth);
    json!({
        "hrv": t.hrv,
        "peripheral_perfusion": t.peripheral_perfusion,
        "muscle_tension": t.muscle_tension,
        "postural_bracing": t.postural_bracing,
        "vocal_register": t.vocal_register,
        "register_shift": t.register_shift,
        "energy_expenditure": t.energy_expenditure,
    })
}

/// Approximate intermittent autonomic excitation during sustained adult sleep.
pub fn sleep_excitation(minutes_asleep: f64) -> f64 {
    phys::sleep_excitation(minutes_asleep)
}

pub fn physiology_calibration(card: &Json) -> Result<Map<String, Json>> {
    let values = phys::physiology_calibration(&obj(card)).map_err(invalid)?;
    Ok(values.into_iter().map(|(k, v)| (k, json!(v))).collect())
}

/// A current observation replaces the carried level, including an explicit zero.
pub fn felt_pleasure(stimulus: &Json, history: &Json, key: &str, remaining: f64) -> Result<f64> {
    phys::felt_pleasure(&obj(stimulus), &obj(history), key, remaining).map_err(invalid)
}

pub fn recover_distress(previous: f64, baseline: f64, current_stimulus: f64, elapsed_minutes: f64, half_life_minutes: f64) -> f64 {
    phys::recover_distress(previous, baseline as i64, current_stimulus as i64, elapsed_minutes, half_life_minutes)
}

/// Exponential relaxation of a carried hormone level toward its target.
pub fn relax_toward(previous: f64, target: f64, elapsed_minutes: f64, half_life_minutes: f64) -> f64 {
    phys::relax_toward(previous, target, elapsed_minutes, half_life_minutes)
}

/// Integrate the interval before recording the new event's target.
/// `history` carries previous levels/targets; `clock_state` non-empty means a
/// timestamped event advanced the clock this tick.
pub fn advance_hormone(
    history: &Json, clock_state: &serde_json::Map<String, Json>, calibration: &serde_json::Map<String, Json>,
    recovery_scale: f64, hormone_targets: &mut serde_json::Map<String, Json>,
    elapsed_minutes: f64, name: &str, target: f64, decay_key: &str, rise_key: Option<&str>,
) -> Result<f64> {
    let mut hist = obj(history);
    let to_f64s = |m: &serde_json::Map<String, Json>| -> HashMap<String, f64> {
        m.iter().filter_map(|(k, v)| v.as_f64().map(|f| (k.clone(), f))).collect()
    };
    let cal = to_f64s(calibration);
    let mut tick = phys::HormoneTick {
        history: &mut hist,
        hormone_targets: to_f64s(hormone_targets),
        clock_state: !clock_state.is_empty(),
        elapsed_minutes,
        calibration: &cal,
        recovery_scale,
    };
    let out = phys::advance_hormone(&mut tick, name, target, decay_key, rise_key).map_err(invalid)?;
    hormone_targets.insert(name.to_string(), json!(tick.hormone_targets.get(name).copied().unwrap_or(target)));
    Ok(out)
}

/// Set of valid biological-sex values for validation messages.
pub fn known_sexes() -> HashSet<&'static str> {
    phys::ADULT_SEX_PROFILES.keys().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sleep_excitation_peaks_around_75() {
        assert!(sleep_excitation(80.0) > 0.0);
        assert_eq!(sleep_excitation(10.0), 0.0);
        assert!(sleep_excitation(75.0) >= sleep_excitation(20.0));
    }

    #[test]
    fn somatic_profile_and_adult_gate() {
        let card = json!({"biological_sex": "female", "age": 30, "canon_adult": true});
        let profile = somatic_profile(&card).unwrap();
        assert_eq!(profile["estradiol"], json!(65));
        assert!(canon_adult(&card));
        let young = json!({"biological_sex": "female", "age": 15, "canon_adult": true});
        assert!(!canon_adult(&young));
        assert!(somatic_profile(&json!({"somatic_baselines": {"bogus": 5}})).is_err());
    }

    #[test]
    fn felt_pleasure_replaces_or_decays() {
        let stim = json!({"physical_pleasure": 40});
        assert_eq!(felt_pleasure(&stim, &json!({"physical_pleasure": 80}), "physical_pleasure", 0.5).unwrap(), 40.0);
        assert_eq!(felt_pleasure(&json!({}), &json!({"physical_pleasure": 80}), "physical_pleasure", 0.5).unwrap(), 40.0);
        assert!(felt_pleasure(&json!({"physical_pleasure": 400}), &json!({}), "physical_pleasure", 1.0).is_err());
    }

    #[test]
    fn recover_distress_holds_baseline_and_stimulus() {
        assert_eq!(recover_distress(80.0, 10.0, 0.0, 0.0, 2.0), 80.0);
        assert_eq!(recover_distress(0.0, 10.0, 30.0, 5.0, 2.0), 30.0);
        let decayed = recover_distress(100.0, 0.0, 0.0, 2.0, 2.0);
        assert!((decayed - 50.0).abs() < 1e-9);
    }

    #[test]
    fn calibration_validation() {
        assert!(physiology_calibration(&json!({})).is_ok());
        assert!(physiology_calibration(&json!({"physiology_calibration": {"bogus": 1}})).is_err());
        assert!(physiology_calibration(&json!({"physiology_calibration": {"orgasm_threshold": 0}})).is_err());
    }

    #[test]
    fn clamp_is_half_to_even_like_python() {
        assert_eq!(clamp_i(2.5), 2);
        assert_eq!(clamp_i(3.5), 4);
        assert_eq!(clamp_i(50.5), 50);
        assert_eq!(clamp_i(101.0), 100);
    }
}
