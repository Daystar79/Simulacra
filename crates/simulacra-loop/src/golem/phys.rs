//! Port of `golem_physiology.py`: deterministic physiology scales, calibration,
//! and leaf somatic math. Computational only; never touches stimulus history.

use crate::{i, Json, LoopError, Result};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

pub const PLEASURE_HALF_LIFE_MINUTES: f64 = 2.0;
pub const PHYSICAL_PAIN_HALF_LIFE_MINUTES: f64 = 2.0;
pub const EMOTIONAL_DISTRESS_HALF_LIFE_MINUTES: f64 = 20.0;
pub const SOMATIC_DISCOMFORT_HALF_LIFE_MINUTES: f64 = 20.0;
pub const THERMAL_HALF_LIFE_MINUTES: f64 = 10.0;
/// 50 is thermal neutrality on the 0-100 body-temperature scale.
pub const THERMAL_BASELINE: f64 = 50.0;
pub const ACTIVATION_RECOVERY_MINUTES: f64 = 1.0;
pub const SLEEP_PULSE_HALF_LIFE_MINUTES: f64 = 2.0;
pub const SCENE_DAY_SECONDS: f64 = 24.0 * 60.0 * 60.0;
pub const APPRAISAL_HALF_LIFE_SECONDS: f64 = 10.0;

pub fn default_physiology_calibration() -> Map<String, Json> {
    [
        ("hunger_awake_per_hour", 4.0),
        ("hunger_sleeping_per_hour", 2.0),
        ("fatigue_awake_per_hour", 0.8),
        ("fatigue_exertion_per_hour", 0.04),
        ("fatigue_resting_recovery_per_hour", 2.0),
        ("fatigue_sleep_recovery_per_hour", 5.0),
        ("sleep_debt_awake_per_hour", 2.5),
        ("sleep_debt_resting_per_hour", 0.5),
        ("sleep_debt_sleep_recovery_per_hour", 5.7),
        ("max_elapsed_hours_per_tick", 12.0),
        ("sexual_arousal_half_life_minutes", 12.0),
        ("orgasm_threshold", 85.0),
        ("orgasm_recovery_minutes", 10.0),
        ("excitation_transfer_gain", 0.35),
        ("tactile_excitation_gain", 0.5),
        ("resolution_half_life_divisor", 4.0),
        ("cortisol_rise_half_life_minutes", 15.0),
        ("cortisol_decay_half_life_minutes", 45.0),
        ("adrenaline_rise_half_life_minutes", 2.0),
        ("adrenaline_decay_half_life_minutes", 8.0),
        ("dopamine_half_life_minutes", 15.0),
        ("serotonin_half_life_minutes", 240.0),
        ("oxytocin_half_life_minutes", 20.0),
        ("vasopressin_half_life_minutes", 30.0),
        ("endorphin_half_life_minutes", 30.0),
        ("melatonin_half_life_minutes", 120.0),
        ("shock_ceiling_multiplier", 1.5),
        ("exhaustion_onset_load", 45.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), json!(v)))
    .collect()
}

pub const HORMONE_NAMES: [&str; 7] = [
    "adrenaline", "dopamine", "serotonin", "oxytocin", "vasopressin", "endorphins", "melatonin",
];

pub fn hormone_resting_levels() -> Map<String, Json> {
    [
        ("adrenaline", 8.0),
        ("dopamine", 25.0),
        ("serotonin", 50.0),
        ("oxytocin", 15.0),
        ("vasopressin", 5.0),
        ("endorphins", 15.0),
        ("melatonin", 0.0),
        ("cortisol", 15.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), json!(v)))
    .collect()
}

/// (factor, label, half_life_seconds, stress_weight, immediate_onset)
pub fn exposure_responses() -> Vec<(&'static str, &'static str, f64, f64, bool)> {
    vec![
        ("cold", "Cold discomfort", 300.0, 0.25, false),
        ("heat", "Heat discomfort", 300.0, 0.25, false),
        ("noise", "Noise discomfort", 2.0, 0.20, true),
        ("bright_light", "Bright light discomfort", 5.0, 0.15, true),
    ]
}

pub const APPRAISAL_SIGNALS: [&str; 10] = [
    "interest", "attraction", "disgust", "unease", "uncertainty", "anticipation", "loss", "frustration", "delight", "relief",
];

pub fn appraisal_half_lives() -> Map<String, Json> {
    [
        ("interest", SCENE_DAY_SECONDS),
        ("loss", SCENE_DAY_SECONDS),
        ("anticipation", SCENE_DAY_SECONDS / 8.0),
        ("attraction", SCENE_DAY_SECONDS / 48.0),
        ("delight", SCENE_DAY_SECONDS / 24.0),
        ("relief", SCENE_DAY_SECONDS / 24.0),
        ("frustration", SCENE_DAY_SECONDS / 48.0),
        ("unease", SCENE_DAY_SECONDS / 48.0),
        ("uncertainty", SCENE_DAY_SECONDS / 48.0),
        ("disgust", SCENE_DAY_SECONDS / 288.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), json!(v)))
    .collect()
}

pub fn felt_emotion_half_lives() -> Map<String, Json> {
    let mut base = appraisal_half_lives();
    base.insert("curiosity".to_string(), base.get("interest").cloned().unwrap_or(Json::Null));
    base.insert("grief".to_string(), base.get("loss").cloned().unwrap_or(Json::Null));
    let extra: [(&str, f64); 24] = [
        ("embarrassment", SCENE_DAY_SECONDS / 288.0),
        ("shame", SCENE_DAY_SECONDS / 144.0),
        ("humiliation", SCENE_DAY_SECONDS / 96.0),
        ("contempt", SCENE_DAY_SECONDS / 96.0),
        ("amusement", SCENE_DAY_SECONDS / 48.0),
        ("jealousy", SCENE_DAY_SECONDS / 48.0),
        ("envy", SCENE_DAY_SECONDS / 48.0),
        ("dread", SCENE_DAY_SECONDS / 48.0),
        ("guilt", SCENE_DAY_SECONDS / 24.0),
        ("resentment", SCENE_DAY_SECONDS / 24.0),
        ("longing", SCENE_DAY_SECONDS / 24.0),
        ("wonder", SCENE_DAY_SECONDS / 24.0),
        ("awe", SCENE_DAY_SECONDS / 24.0),
        ("bitterness", SCENE_DAY_SECONDS / 12.0),
        ("loneliness", SCENE_DAY_SECONDS / 12.0),
        ("hope", SCENE_DAY_SECONDS / 4.0),
        ("nostalgia", SCENE_DAY_SECONDS / 4.0),
        ("contentment", SCENE_DAY_SECONDS / 8.0),
        ("pride", SCENE_DAY_SECONDS / 8.0),
        ("gratitude", SCENE_DAY_SECONDS / 8.0),
        ("serenity", SCENE_DAY_SECONDS / 8.0),
        ("affection", SCENE_DAY_SECONDS),
        ("possessiveness", SCENE_DAY_SECONDS),
        ("grief2", SCENE_DAY_SECONDS),
    ];
    for (k, v) in extra {
        if k != "grief2" {
            base.insert(k.to_string(), json!(v));
        }
    }
    base
}

pub fn somatic_baselines() -> Map<String, Json> {
    [("estradiol", 50i64), ("testosterone", 50i64), ("resting_register", 50i64)]
        .into_iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect()
}

pub fn adult_sex_profiles() -> Map<String, Json> {
    json!({
        "female": {"estradiol": 65, "testosterone": 30, "resting_register": 62},
        "male": {"estradiol": 35, "testosterone": 70, "resting_register": 38},
        "intersex": {}, "unspecified": {},
    })
    .as_object()
    .cloned()
    .unwrap()
}

pub fn genital_response_sites() -> Map<String, Json> {
    json!({
        "clitoris": ["fullness", 0, 0.9], "labia": ["warmth", 10, 0.7],
        "vagina": ["fullness", 20, 0.55], "penis": ["fullness", 0, 0.9],
        "scrotum": ["tension", 20, 0.5],
    })
    .as_object()
    .cloned()
    .unwrap()
}

pub fn default_arousal_regions() -> Map<String, Json> {
    json!({
        "female": ["clitoris", "labia", "vagina"], "male": ["penis", "scrotum"],
        "intersex": [], "unspecified": [],
    })
    .as_object()
    .cloned()
    .unwrap()
}

/// Non-sexual pleasure sub-channels.
pub const PLEASURE_SUBCHANNELS: [&str; 3] = ["social_comfort", "playful_stimulation", "visceral_comfort"];

/// 0-100 integer clamp.
pub fn clamp_i(val: f64) -> i64 {
    crate::clamp(val)
}

/// Sub-additive summation of parallel 0-100 inputs.
pub fn combine_levels(levels: &[f64]) -> f64 {
    crate::combine_levels(levels)
}

pub fn biological_sex(card: &Json) -> Result<String> {
    let sex = crate::get_s(card, "biological_sex").unwrap_or("unspecified");
    let sex = if sex.is_empty() { "unspecified" } else { sex };
    let lowered = sex.trim().to_lowercase();
    if !["female", "male", "intersex", "unspecified"].contains(&lowered.as_str()) {
        return Err(LoopError::invalid("biological_sex must be female, male, intersex, or unspecified"));
    }
    Ok(lowered)
}

pub fn arousal_regions(card: &Json) -> Result<Vec<String>> {
    let sites = genital_response_sites();
    let default_for = |card: &Json| -> Vec<String> {
        default_arousal_regions()[&biological_sex(card).unwrap_or_else(|_| "unspecified".to_string())]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    };
    match card.get("arousal_regions") {
        None | Some(Value::Null) => Ok(default_for(card)),
        Some(Value::Array(list)) => {
            let mut out = Vec::new();
            for site in list {
                let site = crate::s(site).ok_or_else(|| {
                    LoopError::invalid(format!(
                        "arousal_regions must be a list of sites from {}",
                        sites.keys().cloned().collect::<Vec<_>>().join(", ")
                    ))
                })?;
                if !sites.contains_key(site) {
                    return Err(LoopError::invalid(format!(
                        "arousal_regions must be a list of sites from {}",
                        sites.keys().cloned().collect::<Vec<_>>().join(", ")
                    )));
                }
                if !out.contains(&site.to_string()) {
                    out.push(site.to_string());
                }
            }
            Ok(out)
        }
        Some(_) => Err(LoopError::invalid("arousal_regions must be a list of known sites")),
    }
}

/// Unknown or unparseable ages use the existing unknown-age default.
pub fn card_age(card: &Json) -> i64 {
    card.get("age").and_then(|v| v.as_i64()).unwrap_or(0)
}

pub fn canon_adult(card: &Json) -> bool {
    card.get("canon_adult").and_then(|v| v.as_bool()).unwrap_or(false) && card_age(card) >= 18
}

pub fn somatic_profile(card: &Json) -> Result<Map<String, Json>> {
    let sex = biological_sex(card)?;
    let mut baselines = somatic_baselines();
    if card_age(card) >= 18 {
        if let Some(profile) = adult_sex_profiles().get(&sex).and_then(|p| p.as_object()) {
            for (k, v) in profile {
                baselines.insert(k.clone(), v.clone());
            }
        }
    }
    let custom = card.get("somatic_baselines").cloned().unwrap_or(Json::Object(Map::new()));
    let custom_obj = custom.as_object().cloned().unwrap_or_default();
    for k in custom_obj.keys() {
        if !baselines.contains_key(k) {
            return Err(LoopError::invalid("somatic_baselines accepts estradiol, testosterone, and resting_register"));
        }
    }
    for (k, v) in &custom_obj {
        match i(v) {
            Some(n) if (0..=100).contains(&n) => {
                baselines.insert(k.clone(), json!(n));
            }
            _ => return Err(LoopError::invalid(format!("somatic_baselines.{k} must be an integer from 0 to 100"))),
        }
    }
    Ok(baselines)
}

pub fn somatic_telemetry(
    profile: &Json, arousal: f64, stress_load: f64, cortisol: f64, exertion: f64, fatigue: f64, warmth: f64,
) -> Json {
    let effort = 0.55 * exertion + 0.25 * arousal + 0.2 * stress_load;
    let tension = clamp_i(0.45 * stress_load + 0.3 * arousal + 0.25 * exertion) as f64;
    let resting_register = profile.get("resting_register").and_then(|v| v.as_f64()).unwrap_or(50.0);
    json!({
        "hrv": clamp_i(82.0 - 0.45 * arousal - 0.22 * cortisol - 0.12 * fatigue),
        "peripheral_perfusion": clamp_i(55.0 + 0.25 * warmth - 0.35 * stress_load),
        "muscle_tension": tension as i64,
        "postural_bracing": clamp_i(0.55 * stress_load + 0.30 * tension),
        "vocal_register": clamp_i(resting_register + 0.22 * tension - 0.08 * fatigue),
        "register_shift": clamp_i(50.0 + 0.22 * tension - 0.08 * fatigue),
        "energy_expenditure": clamp_i(effort),
    })
}

/// Approximate intermittent autonomic excitation during sustained adult sleep.
pub fn sleep_excitation(minutes_asleep: f64) -> f64 {
    let phase = minutes_asleep % 90.0;
    let rising = if phase <= 75.0 { ((phase - 55.0) / 20.0).max(0.0) } else { 0.0 };
    let since_peak = (minutes_asleep - 75.0) % 90.0;
    let falling = if minutes_asleep >= 75.0 { 2f64.powf(-since_peak / SLEEP_PULSE_HALF_LIFE_MINUTES) } else { 0.0 };
    24.0 * rising.max(falling)
}

pub fn physiology_calibration(card: &Json) -> Result<Map<String, Json>> {
    let defaults = default_physiology_calibration();
    let configured = card.get("physiology_calibration").cloned().unwrap_or(Json::Object(Map::new()));
    let configured_obj = configured.as_object().cloned().unwrap_or_default();
    for k in configured_obj.keys() {
        if !defaults.contains_key(k) {
            return Err(LoopError::invalid("physiology_calibration must contain only documented rate keys"));
        }
    }
    let mut values = defaults.clone();
    for (k, v) in &configured_obj {
        values.insert(k.clone(), v.clone());
    }
    for (k, v) in &values {
        match v.as_f64() {
            Some(n) if n.is_finite() && n >= 0.0 => {}
            _ => return Err(LoopError::invalid(format!("physiology_calibration.{k} must be a finite nonnegative number"))),
        }
    }
    let positive = [
        "max_elapsed_hours_per_tick", "sexual_arousal_half_life_minutes", "orgasm_recovery_minutes",
        "resolution_half_life_divisor", "cortisol_rise_half_life_minutes", "cortisol_decay_half_life_minutes",
        "adrenaline_rise_half_life_minutes", "adrenaline_decay_half_life_minutes", "dopamine_half_life_minutes",
        "serotonin_half_life_minutes", "oxytocin_half_life_minutes", "vasopressin_half_life_minutes",
        "endorphin_half_life_minutes", "melatonin_half_life_minutes",
    ];
    for key in positive {
        if values[key].as_f64().unwrap_or(0.0) <= 0.0 {
            return Err(LoopError::invalid(format!("physiology_calibration.{key} must be positive")));
        }
    }
    if values["resolution_half_life_divisor"].as_f64().unwrap_or(0.0) < 1.0 {
        return Err(LoopError::invalid("physiology_calibration.resolution_half_life_divisor must be at least 1"));
    }
    if values["cortisol_decay_half_life_minutes"].as_f64().unwrap_or(0.0)
        < values["cortisol_rise_half_life_minutes"].as_f64().unwrap_or(0.0)
    {
        return Err(LoopError::invalid(
            "physiology_calibration.cortisol_decay_half_life_minutes must be at least cortisol_rise_half_life_minutes",
        ));
    }
    if values["adrenaline_decay_half_life_minutes"].as_f64().unwrap_or(0.0)
        < values["adrenaline_rise_half_life_minutes"].as_f64().unwrap_or(0.0)
    {
        return Err(LoopError::invalid(
            "physiology_calibration.adrenaline_decay_half_life_minutes must be at least adrenaline_rise_half_life_minutes",
        ));
    }
    let shock = values["shock_ceiling_multiplier"].as_f64().unwrap_or(0.0);
    if shock <= 0.0 || shock > 10.0 {
        return Err(LoopError::invalid("physiology_calibration.shock_ceiling_multiplier must be between 0 and 10"));
    }
    let onset = values["exhaustion_onset_load"].as_f64().unwrap_or(0.0);
    if !(0.0..=100.0).contains(&onset) {
        return Err(LoopError::invalid("physiology_calibration.exhaustion_onset_load must be between 0 and 100"));
    }
    for key in ["excitation_transfer_gain", "tactile_excitation_gain"] {
        if values[key].as_f64().unwrap_or(0.0) > 1.0 {
            return Err(LoopError::invalid(format!("physiology_calibration.{key} must be between 0 and 1")));
        }
    }
    let threshold = values["orgasm_threshold"].as_f64().unwrap_or(0.0);
    if !(1.0..=100.0).contains(&threshold) {
        return Err(LoopError::invalid("physiology_calibration.orgasm_threshold must be between 1 and 100"));
    }
    Ok(values.into_iter().map(|(k, v)| (k, json!(v.as_f64().unwrap()))).collect())
}

/// A current observation replaces the carried level, including an explicit zero.
pub fn felt_pleasure(stimulus: &Json, history: &Json, key: &str, remaining: f64) -> Result<f64> {
    if let Some(v) = stimulus.get(key) {
        match i(v) {
            Some(n) if (0..=100).contains(&n) => return Ok(n as f64),
            _ => return Err(LoopError::invalid(format!("{key} must be an integer from 0 to 100"))),
        }
    }
    Ok(history.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0) * remaining)
}

pub fn recover_distress(previous: f64, baseline: f64, current_stimulus: f64, elapsed_minutes: f64, half_life_minutes: f64) -> f64 {
    let remaining = 2f64.powf(-elapsed_minutes / half_life_minutes);
    let residual = baseline + (previous - baseline) * remaining;
    residual.max(baseline).max(current_stimulus)
}

/// Exponential relaxation of a carried hormone level toward its target.
pub fn relax_toward(previous: f64, target: f64, elapsed_minutes: f64, half_life_minutes: f64) -> f64 {
    target + (previous - target) * 2f64.powf(-elapsed_minutes / half_life_minutes)
}

/// Integrate the interval before recording the new event's target.
/// `history` carries previous levels/targets; `clock_state` non-empty means a
/// timestamped event advanced the clock this tick.
pub fn advance_hormone(
    history: &Json, clock_state: &serde_json::Map<String, Json>, calibration: &serde_json::Map<String, Json>,
    recovery_scale: f64, hormone_targets: &mut serde_json::Map<String, Json>,
    elapsed_minutes: f64, name: &str, target: f64, decay_key: &str, rise_key: Option<&str>,
) -> f64 {
    let resting = hormone_resting_levels()[name].as_f64().unwrap_or(0.0);
    hormone_targets.insert(name.to_string(), json!(target));
    let (interval_target, starting_level) = if !clock_state.is_empty() {
        let previous_targets = history.get("hormone_targets").and_then(|t| t.as_object()).cloned().unwrap_or_default();
        (previous_targets.get(name).and_then(|v| v.as_f64()).unwrap_or(resting), resting)
    } else {
        (target, if name == "cortisol" { resting } else { target })
    };
    let previous = if name == "cortisol" {
        history.get("cortisol").and_then(|v| v.as_f64()).unwrap_or(starting_level)
    } else {
        history
            .get("hormones")
            .and_then(|h| h.get(name))
            .and_then(|v| v.as_f64())
            .unwrap_or(starting_level)
    };
    let half_life_key = match rise_key {
        Some(rk) if interval_target > previous => rk,
        _ => decay_key,
    };
    let half_life = calibration[half_life_key].as_f64().unwrap_or(10.0);
    relax_toward(previous, interval_target, elapsed_minutes, half_life * recovery_scale)
}

/// Set of valid biological-sex values for validation messages.
pub fn known_sexes() -> HashSet<&'static str> {
    HashSet::from(["female", "male", "intersex", "unspecified"])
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
}
