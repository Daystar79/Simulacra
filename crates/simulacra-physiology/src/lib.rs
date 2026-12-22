//! Deterministic physiology scales, calibration, and leaf somatic math.
//!
//! Port of `scripts/golem_physiology.py` and `scripts/golem_time.py` from the
//! Simulacra Python pipeline. Constants and helpers shared across the Golem
//! pipeline: 0-100 clamp, sub-additive summation, recovery/half-life helpers,
//! the somatic profile and genital response layout, the card-tunable
//! physiology calibration values, and the event clock (timestamp parsing and
//! elapsed-time computation). This crate is computational only; it never
//! touches stimulus history beyond the values handed to it.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use lazy_static::lazy_static;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

/// Free-form JSON object, the Rust stand-in for the Python `dict` arguments.
pub type JsonObject = Map<String, Value>;

/// Errors raised where the Python code raises `ValueError`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PhysiologyError {
    #[error("{0}")]
    Invalid(String),
}

fn err(msg: impl Into<String>) -> PhysiologyError {
    PhysiologyError::Invalid(msg.into())
}

// ---------------------------------------------------------------------------
// Scalar constants
// ---------------------------------------------------------------------------

pub const PLEASURE_HALF_LIFE_MINUTES: f64 = 2.0;
pub const PHYSICAL_PAIN_HALF_LIFE_MINUTES: f64 = 2.0;
pub const EMOTIONAL_DISTRESS_HALF_LIFE_MINUTES: f64 = 20.0;
/// Localized somatic strain (soreness, eye strain, headache) lingers longer
/// than acute pain but is still a body signal, not an emotional one.
pub const SOMATIC_DISCOMFORT_HALF_LIFE_MINUTES: f64 = 20.0;
/// Core temperature relaxes toward the environmental target over minutes.
pub const THERMAL_HALF_LIFE_MINUTES: f64 = 10.0;
/// 50 is thermal neutrality on the 0-100 body-temperature scale.
pub const THERMAL_BASELINE: f64 = 50.0;

pub const APPRAISAL_HALF_LIFE_SECONDS: f64 = 10.0;
/// Scene-time half-lives are expressed against one simulated day.
pub const SCENE_DAY_SECONDS: f64 = 24.0 * 60.0 * 60.0;

pub const ACTIVATION_RECOVERY_MINUTES: f64 = 1.0;
pub const SLEEP_PULSE_HALF_LIFE_MINUTES: f64 = 2.0;

// ---------------------------------------------------------------------------
// Tuple/array constants
// ---------------------------------------------------------------------------

/// Regulatory hormones carried in `history["hormones"]`.
pub const HORMONE_NAMES: [&str; 7] = [
    "adrenaline",
    "dopamine",
    "serotonin",
    "oxytocin",
    "vasopressin",
    "endorphins",
    "melatonin",
];

pub const APPRAISAL_SIGNALS: [&str; 10] = [
    "interest",
    "attraction",
    "disgust",
    "unease",
    "uncertainty",
    "anticipation",
    "loss",
    "frustration",
    "delight",
    "relief",
];

/// Non-sexual pleasure sub-channels. `physical_pleasure` remains the general
/// channel; these tag distinct comfort modalities so a warm meal or a hug does
/// not read as sexual and sexual_pleasure never inherits from them.
pub const PLEASURE_SUBCHANNELS: [&str; 3] =
    ["social_comfort", "playful_stimulation", "visceral_comfort"];

// ---------------------------------------------------------------------------
// Map constants
// ---------------------------------------------------------------------------

/// One entry of [`EXPOSURE_RESPONSES`]. Half-lives are in seconds; sensory
/// loads can rise immediately when `rises_immediately` is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExposureResponse {
    pub label: &'static str,
    pub half_life_seconds: f64,
    pub gain: f64,
    pub rises_immediately: bool,
}

/// One entry of [`GENITAL_RESPONSE_SITES`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenitalResponseSite {
    pub sensation: &'static str,
    pub offset: f64,
    pub gain: f64,
}

lazy_static! {
    /// Physiological rates are per simulated hour. Cards may override these
    /// under `physiology_calibration`; old cards use the shared,
    /// character-neutral defaults.
    pub static ref DEFAULT_PHYSIOLOGY_CALIBRATION: HashMap<&'static str, f64> = {
        let mut m = HashMap::new();
        m.insert("hunger_awake_per_hour", 4.0);
        m.insert("hunger_sleeping_per_hour", 2.0);
        m.insert("fatigue_awake_per_hour", 0.8);
        m.insert("fatigue_exertion_per_hour", 0.04);
        m.insert("fatigue_resting_recovery_per_hour", 2.0);
        m.insert("fatigue_sleep_recovery_per_hour", 5.0);
        m.insert("sleep_debt_awake_per_hour", 2.5);
        m.insert("sleep_debt_resting_per_hour", 0.5);
        // Calibrated against her recorded ledger: an observed overnight sleep
        // cleared debt 46 -> 0.4 in 8 hours, i.e. 5.7 per hour of sleep.
        m.insert("sleep_debt_sleep_recovery_per_hour", 5.7);
        // Offline time cannot fast-forward the body: one tick integrates at
        // most 12 simulated hours, whatever the real gap.
        m.insert("max_elapsed_hours_per_tick", 12.0);
        m.insert("sexual_arousal_half_life_minutes", 12.0);
        m.insert("orgasm_threshold", 85.0);
        m.insert("orgasm_recovery_minutes", 10.0);
        // Adult response fidelity defaults.
        m.insert("excitation_transfer_gain", 0.35);
        m.insert("tactile_excitation_gain", 0.5);
        m.insert("resolution_half_life_divisor", 4.0);
        // Stress and endurance fidelity: plasma cortisol clears in roughly an
        // hour, moderate threat suppresses genital response well before it
        // becomes acute, and a full day without sleep is already exhausting.
        m.insert("cortisol_rise_half_life_minutes", 15.0);
        m.insert("cortisol_decay_half_life_minutes", 45.0);
        // Regulatory hormone kinetics. Adrenaline is phasic (fast rise, fast
        // clear); the others relax toward their targets on a single half-life.
        m.insert("adrenaline_rise_half_life_minutes", 2.0);
        m.insert("adrenaline_decay_half_life_minutes", 8.0);
        m.insert("dopamine_half_life_minutes", 15.0);
        m.insert("serotonin_half_life_minutes", 240.0);
        m.insert("oxytocin_half_life_minutes", 20.0);
        m.insert("vasopressin_half_life_minutes", 30.0);
        m.insert("endorphin_half_life_minutes", 30.0);
        m.insert("melatonin_half_life_minutes", 120.0);
        m.insert("shock_ceiling_multiplier", 1.5);
        m.insert("exhaustion_onset_load", 45.0);
        m
    };

    /// Each neutral point is the resting target, so default cards see no
    /// behavior change.
    pub static ref HORMONE_RESTING_LEVELS: HashMap<&'static str, f64> = {
        let mut m = HashMap::new();
        m.insert("adrenaline", 8.0);
        m.insert("dopamine", 25.0);
        m.insert("serotonin", 50.0);
        m.insert("oxytocin", 15.0);
        m.insert("vasopressin", 5.0);
        m.insert("endorphins", 15.0);
        m.insert("melatonin", 0.0);
        m.insert("cortisol", 15.0);
        m
    };

    pub static ref EXPOSURE_RESPONSES: HashMap<&'static str, ExposureResponse> = {
        let mut m = HashMap::new();
        m.insert("cold", ExposureResponse { label: "Cold discomfort", half_life_seconds: 300.0, gain: 0.25, rises_immediately: false });
        m.insert("heat", ExposureResponse { label: "Heat discomfort", half_life_seconds: 300.0, gain: 0.25, rises_immediately: false });
        m.insert("noise", ExposureResponse { label: "Noise discomfort", half_life_seconds: 2.0, gain: 0.20, rises_immediately: true });
        m.insert("bright_light", ExposureResponse { label: "Bright light discomfort", half_life_seconds: 5.0, gain: 0.15, rises_immediately: true });
        m
    };

    pub static ref APPRAISAL_HALF_LIVES: HashMap<&'static str, f64> = {
        let mut m = HashMap::new();
        m.insert("interest", SCENE_DAY_SECONDS);
        m.insert("loss", SCENE_DAY_SECONDS);
        m.insert("anticipation", SCENE_DAY_SECONDS / 8.0);
        m.insert("attraction", SCENE_DAY_SECONDS / 48.0);
        m.insert("delight", SCENE_DAY_SECONDS / 24.0);
        m.insert("relief", SCENE_DAY_SECONDS / 24.0);
        m.insert("frustration", SCENE_DAY_SECONDS / 48.0);
        m.insert("unease", SCENE_DAY_SECONDS / 48.0);
        m.insert("uncertainty", SCENE_DAY_SECONDS / 48.0);
        m.insert("disgust", SCENE_DAY_SECONDS / 288.0);
        m
    };

    /// Appraisal half-lives plus named complex emotions authored on the same
    /// scene-time scale: short flashes first, then feelings that outlast a
    /// scene, then enduring states.
    pub static ref FELT_EMOTION_HALF_LIVES: HashMap<&'static str, f64> = {
        let mut m: HashMap<&'static str, f64> = APPRAISAL_HALF_LIVES.clone();
        // Felt curiosity is a report. Golem's object-bound drive is tracked separately.
        m.insert("curiosity", SCENE_DAY_SECONDS);
        m.insert("grief", APPRAISAL_HALF_LIVES["loss"]);
        m.insert("embarrassment", SCENE_DAY_SECONDS / 288.0); // ~5 minutes
        m.insert("shame", SCENE_DAY_SECONDS / 144.0);          // ~10 minutes
        m.insert("humiliation", SCENE_DAY_SECONDS / 96.0);    // ~15 minutes
        m.insert("contempt", SCENE_DAY_SECONDS / 96.0);
        m.insert("amusement", SCENE_DAY_SECONDS / 48.0);
        m.insert("jealousy", SCENE_DAY_SECONDS / 48.0);       // ~30 minutes
        m.insert("envy", SCENE_DAY_SECONDS / 48.0);
        m.insert("dread", SCENE_DAY_SECONDS / 48.0);
        m.insert("guilt", SCENE_DAY_SECONDS / 24.0);          // ~1 hour
        m.insert("resentment", SCENE_DAY_SECONDS / 24.0);
        m.insert("longing", SCENE_DAY_SECONDS / 24.0);
        m.insert("wonder", SCENE_DAY_SECONDS / 24.0);
        m.insert("awe", SCENE_DAY_SECONDS / 24.0);
        m.insert("bitterness", SCENE_DAY_SECONDS / 12.0);      // ~2 hours
        m.insert("loneliness", SCENE_DAY_SECONDS / 12.0);
        m.insert("hope", SCENE_DAY_SECONDS / 4.0);            // ~6 hours
        m.insert("nostalgia", SCENE_DAY_SECONDS / 4.0);
        m.insert("contentment", SCENE_DAY_SECONDS / 8.0);     // ~3 hours
        m.insert("pride", SCENE_DAY_SECONDS / 8.0);
        m.insert("gratitude", SCENE_DAY_SECONDS / 8.0);
        m.insert("serenity", SCENE_DAY_SECONDS / 8.0);
        m.insert("affection", SCENE_DAY_SECONDS);              // ~a day
        m.insert("possessiveness", SCENE_DAY_SECONDS);
        m
    };

    /// Fictional adult reference points on independent 0-100 scales.
    pub static ref SOMATIC_BASELINES: HashMap<&'static str, i64> = {
        let mut m = HashMap::new();
        m.insert("estradiol", 50);
        m.insert("testosterone", 50);
        m.insert("resting_register", 50);
        m
    };

    pub static ref ADULT_SEX_PROFILES: HashMap<&'static str, HashMap<&'static str, i64>> = {
        let mut m = HashMap::new();
        m.insert("female", {
            let mut p = HashMap::new();
            p.insert("estradiol", 65);
            p.insert("testosterone", 30);
            p.insert("resting_register", 62);
            p
        });
        m.insert("male", {
            let mut p = HashMap::new();
            p.insert("estradiol", 35);
            p.insert("testosterone", 70);
            p.insert("resting_register", 38);
            p
        });
        m.insert("intersex", HashMap::new());
        m.insert("unspecified", HashMap::new());
        m
    };

    /// Extra sites for the adult arousal map. Cards can select any
    /// combination independently of endocrine calibration.
    pub static ref GENITAL_RESPONSE_SITES: HashMap<&'static str, GenitalResponseSite> = {
        let mut m = HashMap::new();
        m.insert("clitoris", GenitalResponseSite { sensation: "fullness", offset: 0.0, gain: 0.9 });
        m.insert("labia", GenitalResponseSite { sensation: "warmth", offset: 10.0, gain: 0.7 });
        m.insert("vagina", GenitalResponseSite { sensation: "fullness", offset: 20.0, gain: 0.55 });
        m.insert("penis", GenitalResponseSite { sensation: "fullness", offset: 0.0, gain: 0.9 });
        m.insert("scrotum", GenitalResponseSite { sensation: "tension", offset: 20.0, gain: 0.5 });
        m
    };

    /// Canonical site order, used for stable error messages.
    pub static ref GENITAL_RESPONSE_SITE_ORDER: [&'static str; 5] =
        ["clitoris", "labia", "vagina", "penis", "scrotum"];

    pub static ref DEFAULT_AROUSAL_REGIONS: HashMap<&'static str, Vec<&'static str>> = {
        let mut m = HashMap::new();
        m.insert("female", vec!["clitoris", "labia", "vagina"]);
        m.insert("male", vec!["penis", "scrotum"]);
        m.insert("intersex", Vec::new());
        m.insert("unspecified", Vec::new());
        m
    };
}

// ---------------------------------------------------------------------------
// Rounding helpers (Python semantics: round-half-to-even)
// ---------------------------------------------------------------------------

/// `round(x)` in Python 3 rounds half to even; Rust's `f64::round` rounds half
/// away from zero, so replicate Python here for identical clamp/duration output.
fn py_round_i64(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    let floor = x.floor();
    let frac = x - floor;
    if frac > 0.5 {
        (floor + 1.0) as i64
    } else if frac < 0.5 {
        floor as i64
    } else if (floor as i64) % 2 == 0 {
        floor as i64
    } else {
        (floor + 1.0) as i64
    }
}

/// `round(x, digits)` in Python 3 (round-half-to-even at the given scale).
fn py_round_f64(x: f64, digits: u32) -> f64 {
    let factor = 10f64.powi(digits as i32);
    py_round_i64(x * factor) as f64 / factor
}

/// Store a float as a JSON number, keeping integral values integral (matching
/// Python's int/float distinction when a sequence counter is involved).
fn json_num(x: f64) -> Value {
    if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.0e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

// ---------------------------------------------------------------------------
// Leaf math
// ---------------------------------------------------------------------------

/// Clamp to `[lo, hi]` after rounding half-to-even, like Python's
/// `clamp(val, lo=0, hi=100)`.
pub fn clamp(val: f64, lo: i64, hi: i64) -> i64 {
    py_round_i64(val).max(lo).min(hi)
}

/// The common `clamp(val)` call with the default 0-100 range.
pub fn clamp_default(val: f64) -> i64 {
    clamp(val, 0, 100)
}

/// Sub-additive summation of parallel 0-100 inputs.
///
/// Real dual-control inputs (excitatory or inhibitory signals) summate:
/// several moderate signals outweigh any single one, combined signals
/// saturate instead of stacking linearly. A single input keeps its exact
/// value, so single-channel behavior is unchanged.
pub fn sub_additive_sum(levels: &[f64]) -> f64 {
    let mut retained = 1.0;
    for &level in levels {
        let clamped = level.max(0.0).min(100.0);
        retained *= 1.0 - clamped / 100.0;
    }
    // Round away sub-ULP accumulator drift so repeat ticks stay idempotent.
    py_round_f64(100.0 * (1.0 - retained), 9)
}

/// Python name for [`sub_additive_sum`].
pub fn combine_levels(levels: &[f64]) -> f64 {
    sub_additive_sum(levels)
}

/// Exponential recovery toward a baseline, floored by both the baseline and
/// the current stimulus.
pub fn recover_distress(
    previous: f64,
    baseline: i64,
    current_stimulus: i64,
    elapsed_minutes: f64,
    half_life_minutes: f64,
) -> f64 {
    let remaining = 2f64.powf(-elapsed_minutes / half_life_minutes);
    let residual = baseline as f64 + (previous - baseline as f64) * remaining;
    residual.max(baseline as f64).max(current_stimulus as f64)
}

/// Exponential relaxation of a carried hormone level toward its target.
pub fn relax_toward(
    previous: f64,
    target: f64,
    elapsed_minutes: f64,
    half_life_minutes: f64,
) -> f64 {
    target + (previous - target) * 2f64.powf(-elapsed_minutes / half_life_minutes)
}

/// A current observation replaces the carried level, including an explicit
/// zero; otherwise the carried level decays by `remaining`.
pub fn felt_pleasure(
    stimulus: &JsonObject,
    history: &JsonObject,
    key: &str,
    remaining: f64,
) -> Result<f64, PhysiologyError> {
    if let Some(value) = stimulus.get(key) {
        let n = value
            .as_i64()
            .or_else(|| value.as_u64().and_then(|u| i64::try_from(u).ok()));
        match n {
            Some(n) if (0..=100).contains(&n) => Ok(n as f64),
            _ => Err(err(format!("{key} must be an integer from 0 to 100"))),
        }
    } else {
        Ok(history.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0) * remaining)
    }
}

/// Approximate intermittent autonomic excitation during sustained adult sleep.
pub fn sleep_excitation(minutes_asleep: f64) -> f64 {
    // Sample scene time so a long tick can span a peak.
    let phase = minutes_asleep % 90.0;
    let rising = if phase <= 75.0 {
        ((phase - 55.0) / 20.0).max(0.0)
    } else {
        0.0
    };
    let since_peak = (minutes_asleep - 75.0) % 90.0;
    let falling = if minutes_asleep >= 75.0 {
        2f64.powf(-since_peak / SLEEP_PULSE_HALF_LIFE_MINUTES)
    } else {
        0.0
    };
    24.0 * rising.max(falling)
}

// ---------------------------------------------------------------------------
// Card helpers
// ---------------------------------------------------------------------------

pub fn biological_sex(card: &JsonObject) -> Result<String, PhysiologyError> {
    let raw = match card.get("biological_sex") {
        None | Some(Value::Null) => "unspecified",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => {
            return Err(err(
                "biological_sex must be female, male, intersex, or unspecified",
            ))
        }
    };
    let sex = raw.trim().to_lowercase();
    if ADULT_SEX_PROFILES.contains_key(sex.as_str()) {
        Ok(sex)
    } else {
        Err(err(
            "biological_sex must be female, male, intersex, or unspecified",
        ))
    }
}

/// Selected arousal sites; defaults come from the card's biological sex and
/// explicit lists are deduplicated preserving order.
pub fn arousal_regions(card: &JsonObject) -> Result<Vec<String>, PhysiologyError> {
    let sites_label = GENITAL_RESPONSE_SITE_ORDER.join(", ");
    match card.get("arousal_regions") {
        None | Some(Value::Null) => Ok(DEFAULT_AROUSAL_REGIONS
            [biological_sex(card)?.as_str()]
            .iter()
            .map(|s| s.to_string())
            .collect()),
        Some(Value::Array(items)) => {
            let mut out: Vec<String> = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(site) if GENITAL_RESPONSE_SITES.contains_key(site) => {
                        if !out.iter().any(|s| s == site) {
                            out.push(site.to_string());
                        }
                    }
                    _ => {
                        return Err(err(format!(
                            "arousal_regions must be a list of sites from {sites_label}"
                        )))
                    }
                }
            }
            Ok(out)
        }
        Some(_) => Err(err(format!(
            "arousal_regions must be a list of sites from {sites_label}"
        ))),
    }
}

/// Unknown or unparseable ages use the existing unknown-age default.
pub fn card_age(card: &JsonObject) -> i64 {
    match card.get("age") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() {
                    f.trunc() as i64
                } else {
                    0
                }
            } else {
                0
            }
        }
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        Some(Value::Bool(b)) => i64::from(*b),
        Some(_) => 0,
    }
}

pub fn canon_adult(card: &JsonObject) -> bool {
    card.get("canon_adult").and_then(|v| v.as_bool()).unwrap_or(false) && card_age(card) >= 18
}

/// Fictional endocrine/voice baseline profile for a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SomaticProfile {
    pub estradiol: i64,
    pub testosterone: i64,
    pub resting_register: i64,
}

pub fn somatic_profile(card: &JsonObject) -> Result<SomaticProfile, PhysiologyError> {
    let sex = biological_sex(card)?;
    let mut baselines: HashMap<String, i64> = SOMATIC_BASELINES
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    if card_age(card) >= 18 {
        if let Some(profile) = ADULT_SEX_PROFILES.get(sex.as_str()) {
            for (k, v) in profile.iter() {
                baselines.insert(k.to_string(), *v);
            }
        }
    }
    if let Some(custom) = card.get("somatic_baselines") {
        let obj = match custom {
            Value::Object(m) => m,
            _ => {
                return Err(err(
                    "somatic_baselines accepts estradiol, testosterone, and resting_register",
                ))
            }
        };
        for (key, value) in obj {
            if !baselines.contains_key(key.as_str()) {
                return Err(err(
                    "somatic_baselines accepts estradiol, testosterone, and resting_register",
                ));
            }
            let n = value
                .as_i64()
                .or_else(|| value.as_u64().and_then(|u| i64::try_from(u).ok()));
            match n {
                Some(n) if (0..=100).contains(&n) => {
                    baselines.insert(key.clone(), n);
                }
                _ => {
                    return Err(err(format!(
                        "somatic_baselines.{key} must be an integer from 0 to 100"
                    )))
                }
            }
        }
    }
    Ok(SomaticProfile {
        estradiol: baselines["estradiol"],
        testosterone: baselines["testosterone"],
        resting_register: baselines["resting_register"],
    })
}

/// Relative simulation indices derived from a somatic profile and current
/// loads. Register is relative to the character's authored voice, perfusion
/// describes peripheral circulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SomaticTelemetry {
    pub hrv: i64,
    pub peripheral_perfusion: i64,
    pub muscle_tension: i64,
    pub postural_bracing: i64,
    pub vocal_register: i64,
    pub register_shift: i64,
    pub energy_expenditure: i64,
}

pub fn somatic_telemetry(
    profile: &SomaticProfile,
    arousal: f64,
    stress_load: f64,
    cortisol: f64,
    exertion: f64,
    fatigue: f64,
    warmth: f64,
) -> SomaticTelemetry {
    let effort = 0.55 * exertion + 0.25 * arousal + 0.2 * stress_load;
    let tension = clamp_default(0.45 * stress_load + 0.3 * arousal + 0.25 * exertion);
    let t = tension as f64;
    SomaticTelemetry {
        hrv: clamp_default(82.0 - 0.45 * arousal - 0.22 * cortisol - 0.12 * fatigue),
        peripheral_perfusion: clamp_default(55.0 + 0.25 * warmth - 0.35 * stress_load),
        muscle_tension: tension,
        postural_bracing: clamp_default(0.55 * stress_load + 0.30 * t),
        vocal_register: clamp_default(
            profile.resting_register as f64 + 0.22 * t - 0.08 * fatigue,
        ),
        register_shift: clamp_default(50.0 + 0.22 * t - 0.08 * fatigue),
        energy_expenditure: clamp_default(effort),
    }
}

// ---------------------------------------------------------------------------
// Physiology calibration
// ---------------------------------------------------------------------------

fn is_falsy(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64().map(|f| f == 0.0).unwrap_or(false),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(_) => false,
    }
}

/// Merge a card's `physiology_calibration` over the shared defaults and
/// validate every rate. Returns the full calibration with float values.
pub fn validate_physiology_calibration(
    card: &JsonObject,
) -> Result<HashMap<String, f64>, PhysiologyError> {
    let empty = Map::new();
    let configured: &Map<String, Value> = match card.get("physiology_calibration") {
        None => &empty,
        Some(v @ (Value::Object(_) | Value::Null)) => match v {
            Value::Object(m) => m,
            _ => &empty,
        },
        Some(v) if is_falsy(v) => &empty,
        Some(_) => {
            return Err(err(
                "physiology_calibration must contain only documented rate keys",
            ))
        }
    };

    let mut values: HashMap<String, f64> = DEFAULT_PHYSIOLOGY_CALIBRATION
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    for (key, value) in configured {
        if !DEFAULT_PHYSIOLOGY_CALIBRATION.contains_key(key.as_str()) {
            return Err(err(
                "physiology_calibration must contain only documented rate keys",
            ));
        }
        let Some(f) = value.as_f64() else {
            return Err(err(format!(
                "physiology_calibration.{key} must be a finite nonnegative number"
            )));
        };
        if !f.is_finite() || f < 0.0 {
            return Err(err(format!(
                "physiology_calibration.{key} must be a finite nonnegative number"
            )));
        }
        values.insert(key.clone(), f);
    }

    const POSITIVE_KEYS: &[&str] = &[
        "max_elapsed_hours_per_tick",
        "sexual_arousal_half_life_minutes",
        "orgasm_recovery_minutes",
        "resolution_half_life_divisor",
        "cortisol_rise_half_life_minutes",
        "cortisol_decay_half_life_minutes",
        "adrenaline_rise_half_life_minutes",
        "adrenaline_decay_half_life_minutes",
        "dopamine_half_life_minutes",
        "serotonin_half_life_minutes",
        "oxytocin_half_life_minutes",
        "vasopressin_half_life_minutes",
        "endorphin_half_life_minutes",
        "melatonin_half_life_minutes",
    ];
    for key in POSITIVE_KEYS {
        if values[*key] <= 0.0 {
            return Err(err(format!(
                "physiology_calibration.{key} must be positive"
            )));
        }
    }
    if values["resolution_half_life_divisor"] < 1.0 {
        return Err(err(
            "physiology_calibration.resolution_half_life_divisor must be at least 1",
        ));
    }
    if values["cortisol_decay_half_life_minutes"] < values["cortisol_rise_half_life_minutes"] {
        return Err(err(
            "physiology_calibration.cortisol_decay_half_life_minutes must be at least cortisol_rise_half_life_minutes",
        ));
    }
    if values["adrenaline_decay_half_life_minutes"] < values["adrenaline_rise_half_life_minutes"]
    {
        return Err(err(
            "physiology_calibration.adrenaline_decay_half_life_minutes must be at least adrenaline_rise_half_life_minutes",
        ));
    }
    if !(0.0..=10.0).contains(&values["shock_ceiling_multiplier"])
        || values["shock_ceiling_multiplier"] <= 0.0
    {
        return Err(err(
            "physiology_calibration.shock_ceiling_multiplier must be between 0 and 10",
        ));
    }
    if !(0.0..=100.0).contains(&values["exhaustion_onset_load"]) {
        return Err(err(
            "physiology_calibration.exhaustion_onset_load must be between 0 and 100",
        ));
    }
    for key in ["excitation_transfer_gain", "tactile_excitation_gain"] {
        if values[key] > 1.0 {
            return Err(err(format!(
                "physiology_calibration.{key} must be between 0 and 1"
            )));
        }
    }
    if !(1.0..=100.0).contains(&values["orgasm_threshold"]) {
        return Err(err(
            "physiology_calibration.orgasm_threshold must be between 1 and 100",
        ));
    }
    Ok(values)
}

/// Python name for [`validate_physiology_calibration`].
pub fn physiology_calibration(
    card: &JsonObject,
) -> Result<HashMap<String, f64>, PhysiologyError> {
    validate_physiology_calibration(card)
}

// ---------------------------------------------------------------------------
// Hormone integration
// ---------------------------------------------------------------------------

/// The mutable per-tick state consumed by [`advance_hormone`]: the Python code
/// passes a tick namespace `t` with these attributes.
pub struct HormoneTick<'a> {
    pub history: &'a mut JsonObject,
    pub hormone_targets: HashMap<String, f64>,
    pub clock_state: bool,
    pub elapsed_minutes: f64,
    pub calibration: &'a HashMap<String, f64>,
    pub recovery_scale: f64,
}

/// Integrate the interval before recording the new event's target.
pub fn advance_hormone(
    t: &mut HormoneTick<'_>,
    name: &str,
    target: f64,
    decay_key: &str,
    rise_key: Option<&str>,
) -> Result<f64, PhysiologyError> {
    let resting = *HORMONE_RESTING_LEVELS
        .get(name)
        .ok_or_else(|| err(format!("unknown hormone: {name}")))?;
    let previous_targets = t
        .history
        .get("hormone_targets")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    t.hormone_targets.insert(name.to_string(), target);
    let (interval_target, starting_level) = if t.clock_state {
        (
            previous_targets.get(name).and_then(|v| v.as_f64()).unwrap_or(resting),
            resting,
        )
    } else if name == "cortisol" {
        // An explicit elapsed_ms describes time spent under this tick's load.
        (target, resting)
    } else {
        (target, target)
    };
    let previous = if name == "cortisol" {
        t.history
            .get(name)
            .and_then(|v| v.as_f64())
            .unwrap_or(starting_level)
    } else {
        t.history
            .get("hormones")
            .and_then(|v| v.as_object())
            .and_then(|h| h.get(name))
            .and_then(|v| v.as_f64())
            .unwrap_or(starting_level)
    };
    let half_life_key = match rise_key {
        Some(k) if interval_target > previous => k,
        _ => decay_key,
    };
    let half_life = *t
        .calibration
        .get(half_life_key)
        .ok_or_else(|| err(format!("unknown calibration key: {half_life_key}")))?;
    Ok(relax_toward(
        previous,
        interval_target,
        t.elapsed_minutes,
        half_life * t.recovery_scale,
    ))
}

// ---------------------------------------------------------------------------
// Event clock (port of golem_time.py)
// ---------------------------------------------------------------------------

/// Parse an ISO 8601 timestamp that must carry a timezone; returns UTC.
pub fn parse_event_time(value: &str) -> Result<DateTime<Utc>, PhysiologyError> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(value) {
        return Ok(dt.with_timezone(&Utc));
    }
    // datetime.fromisoformat also accepts a space separator and ±HHMM offsets.
    const OFFSET_FORMATS: &[&str] = &[
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%d %H:%M%:z",
        "%Y-%m-%dT%H:%M:%S%.fZ",
        "%Y-%m-%d %H:%M:%S%.fZ",
    ];
    for fmt in OFFSET_FORMATS {
        if let Ok(dt) = DateTime::parse_from_str(value, fmt) {
            return Ok(dt.with_timezone(&Utc));
        }
    }
    // Distinguish "no timezone" from "not a timestamp at all" for the error.
    const NAIVE_FORMATS: &[&str] = &[
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ];
    for fmt in NAIVE_FORMATS {
        if NaiveDateTime::parse_from_str(value, fmt).is_ok() {
            return Err(err("event_at must include a timezone"));
        }
    }
    if NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok() {
        return Err(err("event_at must include a timezone"));
    }
    Err(err("event_at must be an ISO 8601 timestamp with a timezone"))
}

/// Compute elapsed milliseconds from `event_at` timestamps (or accept an
/// explicit `elapsed_ms` on a fresh history) and the history patch to apply.
pub fn event_clock(
    stimulus: &JsonObject,
    history: &JsonObject,
) -> Result<(f64, JsonObject), PhysiologyError> {
    let previous = history.get("last_event_at").and_then(|v| v.as_str());
    if let Some(event_at) = stimulus.get("event_at") {
        if stimulus.contains_key("elapsed_ms") {
            return Err(err("event_at cannot be combined with explicit elapsed time"));
        }
        let raw = event_at
            .as_str()
            .ok_or_else(|| err("event_at must be an ISO 8601 timestamp with a timezone"))?;
        let current = parse_event_time(raw)?;
        let elapsed_ms = match previous {
            Some(p) => (current - parse_event_time(p)?).num_milliseconds() as f64,
            None => 0.0,
        };
        if elapsed_ms < 0.0 {
            return Err(err("event_at is earlier than the last processed event"));
        }
        let sequence = history.get("event_sequence").and_then(|v| v.as_f64()).unwrap_or(0.0) + 1.0;
        let mut patch = Map::new();
        patch.insert("last_event_at".to_string(), Value::String(current.to_rfc3339()));
        patch.insert("event_sequence".to_string(), json_num(sequence));
        Ok((elapsed_ms, patch))
    } else {
        if previous.is_some() {
            return Err(err("event_at is required when continuing timestamped history"));
        }
        if let Some(ms) = stimulus.get("elapsed_ms") {
            let f = ms
                .as_f64()
                .ok_or_else(|| err("elapsed_ms must be a number"))?;
            return Ok((f, Map::new()));
        }
        Ok((0.0, Map::new()))
    }
}

/// Coarse simulation phase for a sampled 90-minute sleep cycle.
pub fn sleep_stage(minutes_asleep: f64) -> &'static str {
    if minutes_asleep % 90.0 >= 65.0 {
        "REM"
    } else {
        "NREM"
    }
}

/// Render a duration the way a person would say it out loud.
pub fn human_duration(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    if seconds < 45.0 {
        return "moments".to_string();
    }
    let minutes = seconds / 60.0;
    if minutes < 1.5 {
        return "about a minute".to_string();
    }
    if minutes < 45.0 {
        return format!("{} minutes", py_round_i64(minutes));
    }
    let hours = minutes / 60.0;
    if hours < 1.5 {
        return "about an hour".to_string();
    }
    if hours < 10.0 {
        return format!("{} hours", py_round_i64(hours));
    }
    if hours < 20.0 {
        return format!("about {} hours", py_round_i64(hours));
    }
    if hours < 36.0 {
        return "about a day".to_string();
    }
    let days = hours / 24.0;
    if days >= 1.5 {
        format!("{} days", py_round_i64(days))
    } else {
        "about a day".to_string()
    }
}

/// Human time-perception factor for a psychosomatic snapshot.
///
/// Absorbed attention compresses the felt gap (time flew); stress and unease
/// stretch it (time dragged). 1.0 is veridical; clamped to [0.5, 2.0].
pub fn subjective_time_scale(snapshot: &JsonObject) -> f64 {
    let body = snapshot.get("autonomic_state").and_then(|v| v.as_object());
    let emotions = snapshot
        .get("affective_state")
        .and_then(|v| v.as_object())
        .and_then(|a| a.get("emotions"))
        .and_then(|v| v.as_object());
    let mut scale: f64 = 1.0;
    if emotions
        .and_then(|e| e.get("interest"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        >= 60.0
    {
        scale *= 0.7;
    }
    let stress = body
        .and_then(|b| b.get("stress"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let unease = emotions
        .and_then(|e| e.get("unease"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    if stress >= 60.0 || unease >= 60.0 {
        scale *= 1.5;
    }
    py_round_f64(scale.max(0.5).min(2.0), 2)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> JsonObject {
        v.as_object().unwrap().clone()
    }

    // -- clamp -------------------------------------------------------------

    #[test]
    fn clamp_rounds_half_to_even_and_bounds() {
        assert_eq!(clamp(50.4, 0, 100), 50);
        assert_eq!(clamp(50.5, 0, 100), 50); // Python round(50.5) == 50
        assert_eq!(clamp(51.5, 0, 100), 52); // Python round(51.5) == 52
        assert_eq!(clamp(2.5, 0, 100), 2);
        assert_eq!(clamp(3.5, 0, 100), 4);
        assert_eq!(clamp(150.0, 0, 100), 100);
        assert_eq!(clamp(-5.0, 0, 100), 0);
        assert_eq!(clamp(7.0, 10, 20), 10);
        assert_eq!(clamp(25.0, 10, 20), 20);
        assert_eq!(clamp_default(42.4), 42);
    }

    // -- sub-additive sum ---------------------------------------------------

    #[test]
    fn sub_additive_sum_single_input_is_identity() {
        assert_eq!(sub_additive_sum(&[50.0]), 50.0);
        assert_eq!(sub_additive_sum(&[0.0]), 0.0);
        assert_eq!(sub_additive_sum(&[100.0]), 100.0);
        assert_eq!(sub_additive_sum(&[]), 0.0);
    }

    #[test]
    fn sub_additive_sum_saturates() {
        assert_eq!(sub_additive_sum(&[50.0, 50.0]), 75.0);
        assert_eq!(sub_additive_sum(&[100.0, 100.0]), 100.0);
        assert_eq!(sub_additive_sum(&[30.0, 40.0, 50.0]), 79.0);
        // Out-of-range inputs clamp into 0-100 first.
        assert_eq!(sub_additive_sum(&[-10.0, 50.0]), 50.0);
        assert_eq!(sub_additive_sum(&[250.0, 50.0]), 100.0);
        assert_eq!(combine_levels(&[50.0, 50.0]), 75.0);
    }

    // -- recovery / relaxation ----------------------------------------------

    #[test]
    fn recover_distress_decays_and_floors() {
        // remaining = 2^-1 = 0.5 -> residual = 10 + 70*0.5 = 45
        assert_eq!(recover_distress(80.0, 10, 0, 20.0, 20.0), 45.0);
        // Current stimulus floors the result.
        assert_eq!(recover_distress(80.0, 10, 60, 20.0, 20.0), 60.0);
        // Zero elapsed keeps the previous value.
        assert_eq!(recover_distress(80.0, 10, 0, 0.0, 20.0), 80.0);
        // Baseline floors long decays.
        assert_eq!(recover_distress(80.0, 10, 0, 10_000.0, 20.0), 10.0);
    }

    #[test]
    fn relax_toward_half_life() {
        assert_eq!(relax_toward(100.0, 0.0, 20.0, 20.0), 50.0);
        // Zero elapsed keeps the previous level.
        assert_eq!(relax_toward(0.0, 100.0, 0.0, 20.0), 0.0);
        assert_eq!(relax_toward(0.0, 100.0, 20.0, 20.0), 50.0);
        assert_eq!(relax_toward(42.0, 42.0, 999.0, 1.0), 42.0);
    }

    #[test]
    fn felt_pleasure_prefers_current_observation() {
        let stimulus = obj(json!({"physical_pleasure": 30}));
        let history = obj(json!({"physical_pleasure": 80}));
        assert_eq!(felt_pleasure(&stimulus, &history, "physical_pleasure", 0.5).unwrap(), 30.0);
        // An explicit zero replaces the carried level too.
        let zero = obj(json!({"physical_pleasure": 0}));
        assert_eq!(felt_pleasure(&zero, &history, "physical_pleasure", 0.5).unwrap(), 0.0);
        // Missing stimulus decays the carried level.
        let none = obj(json!({}));
        assert_eq!(felt_pleasure(&none, &history, "physical_pleasure", 0.5).unwrap(), 40.0);
        assert_eq!(felt_pleasure(&none, &obj(json!({})), "physical_pleasure", 0.5).unwrap(), 0.0);
    }

    #[test]
    fn felt_pleasure_rejects_bad_stimulus() {
        let history = obj(json!({}));
        assert!(felt_pleasure(&obj(json!({"p": 150})), &history, "p", 1.0).is_err());
        assert!(felt_pleasure(&obj(json!({"p": -1})), &history, "p", 1.0).is_err());
        assert!(felt_pleasure(&obj(json!({"p": 3.5})), &history, "p", 1.0).is_err());
        assert!(felt_pleasure(&obj(json!({"p": true})), &history, "p", 1.0).is_err());
    }

    #[test]
    fn sleep_excitation_pulse_shape() {
        assert_eq!(sleep_excitation(0.0), 0.0);
        assert_eq!(sleep_excitation(65.0), 12.0); // rising edge halfway
        assert_eq!(sleep_excitation(75.0), 24.0); // peak
        let tail = sleep_excitation(95.0); // 20 min past peak, 2-min half-life
        assert!((tail - 24.0 * 2f64.powf(-10.0)).abs() < 1e-12);
    }

    // -- card helpers --------------------------------------------------------

    #[test]
    fn biological_sex_validation() {
        assert_eq!(biological_sex(&obj(json!({}))).unwrap(), "unspecified");
        assert_eq!(biological_sex(&obj(json!({"biological_sex": null}))).unwrap(), "unspecified");
        assert_eq!(biological_sex(&obj(json!({"biological_sex": " Female "}))).unwrap(), "female");
        assert!(biological_sex(&obj(json!({"biological_sex": "other"}))).is_err());
        assert!(biological_sex(&obj(json!({"biological_sex": 3}))).is_err());
    }

    #[test]
    fn arousal_regions_defaults_and_validation() {
        assert_eq!(
            arousal_regions(&obj(json!({"biological_sex": "female"}))).unwrap(),
            vec!["clitoris", "labia", "vagina"]
        );
        assert_eq!(
            arousal_regions(&obj(json!({"biological_sex": "male"}))).unwrap(),
            vec!["penis", "scrotum"]
        );
        assert!(arousal_regions(&obj(json!({"biological_sex": "intersex"}))).unwrap().is_empty());
        // Explicit lists validate and dedupe.
        assert_eq!(
            arousal_regions(&obj(json!({"arousal_regions": ["penis", "penis", "scrotum"]}))).unwrap(),
            vec!["penis", "scrotum"]
        );
        assert!(arousal_regions(&obj(json!({"arousal_regions": ["tail"]}))).is_err());
        assert!(arousal_regions(&obj(json!({"arousal_regions": "penis"}))).is_err());
        assert!(arousal_regions(&obj(json!({"arousal_regions": [1]}))).is_err());
    }

    #[test]
    fn card_age_defaults() {
        assert_eq!(card_age(&obj(json!({}))), 0);
        assert_eq!(card_age(&obj(json!({"age": 25}))), 25);
        assert_eq!(card_age(&obj(json!({"age": "30"}))), 30);
        assert_eq!(card_age(&obj(json!({"age": 20.7}))), 20);
        assert_eq!(card_age(&obj(json!({"age": "abc"}))), 0);
        assert_eq!(card_age(&obj(json!({"age": null}))), 0);
    }

    #[test]
    fn canon_adult_requires_flag_and_age() {
        assert!(canon_adult(&obj(json!({"canon_adult": true, "age": 18}))));
        assert!(!canon_adult(&obj(json!({"canon_adult": true, "age": 17}))));
        assert!(!canon_adult(&obj(json!({"age": 30}))));
        assert!(!canon_adult(&obj(json!({"canon_adult": "yes", "age": 30}))));
    }

    #[test]
    fn somatic_profile_baselines_and_overrides() {
        let base = somatic_profile(&obj(json!({}))).unwrap();
        assert_eq!(base, SomaticProfile { estradiol: 50, testosterone: 50, resting_register: 50 });
        let female = somatic_profile(&obj(json!({"biological_sex": "female", "age": 30}))).unwrap();
        assert_eq!(female, SomaticProfile { estradiol: 65, testosterone: 30, resting_register: 62 });
        let male = somatic_profile(&obj(json!({"biological_sex": "male", "age": 18}))).unwrap();
        assert_eq!(male, SomaticProfile { estradiol: 35, testosterone: 70, resting_register: 38 });
        // Minors keep neutral baselines.
        let minor = somatic_profile(&obj(json!({"biological_sex": "male", "age": 10}))).unwrap();
        assert_eq!(minor.resting_register, 50);
        // Custom overrides on top of the sex profile.
        let custom = somatic_profile(&obj(json!({
            "biological_sex": "female", "age": 30, "somatic_baselines": {"estradiol": 80}
        })))
        .unwrap();
        assert_eq!(custom, SomaticProfile { estradiol: 80, testosterone: 30, resting_register: 62 });
    }

    #[test]
    fn somatic_profile_rejects_bad_custom() {
        assert!(somatic_profile(&obj(json!({"somatic_baselines": {"height": 70}}))).is_err());
        assert!(somatic_profile(&obj(json!({"somatic_baselines": {"estradiol": 101}}))).is_err());
        assert!(somatic_profile(&obj(json!({"somatic_baselines": {"estradiol": -1}}))).is_err());
        assert!(somatic_profile(&obj(json!({"somatic_baselines": {"estradiol": 50.5}}))).is_err());
        assert!(somatic_profile(&obj(json!({"somatic_baselines": {"estradiol": true}}))).is_err());
        assert!(somatic_profile(&obj(json!({"somatic_baselines": [1, 2]}))).is_err());
    }

    #[test]
    fn somatic_telemetry_math() {
        let profile = SomaticProfile { estradiol: 50, testosterone: 50, resting_register: 50 };
        let t = somatic_telemetry(&profile, 40.0, 30.0, 20.0, 10.0, 50.0, 60.0);
        // effort = 5.5 + 10 + 6 = 21.5 -> 22 (half-to-even)
        // tension = 13.5 + 12 + 2.5 = 28
        assert_eq!(
            t,
            SomaticTelemetry {
                hrv: 54,               // 82 - 18 - 4.4 - 6 = 53.6 -> 54
                peripheral_perfusion: 60, // 55 + 15 - 10.5 = 59.5 -> 60
                muscle_tension: 28,
                postural_bracing: 25,  // 16.5 + 8.4 = 24.9 -> 25
                vocal_register: 52,    // 50 + 6.16 - 4 = 52.16 -> 52
                register_shift: 52,
                energy_expenditure: 22,
            }
        );
    }

    // -- calibration ----------------------------------------------------------

    #[test]
    fn calibration_defaults_and_override() {
        let cal = validate_physiology_calibration(&obj(json!({}))).unwrap();
        assert_eq!(cal.len(), DEFAULT_PHYSIOLOGY_CALIBRATION.len());
        assert_eq!(cal["hunger_awake_per_hour"], 4.0);
        assert_eq!(cal["sleep_debt_sleep_recovery_per_hour"], 5.7);
        assert_eq!(cal["orgasm_threshold"], 85.0);
        assert_eq!(cal["shock_ceiling_multiplier"], 1.5);

        let custom = validate_physiology_calibration(&obj(json!({
            "physiology_calibration": {"hunger_awake_per_hour": 6, "orgasm_threshold": 90}
        })))
        .unwrap();
        assert_eq!(custom["hunger_awake_per_hour"], 6.0);
        assert_eq!(custom["orgasm_threshold"], 90.0);
        assert_eq!(custom["dopamine_half_life_minutes"], 15.0);
        // Alias matches.
        assert_eq!(
            physiology_calibration(&obj(json!({}))).unwrap()["melatonin_half_life_minutes"],
            120.0
        );
    }

    #[test]
    fn calibration_rejects_bad_values() {
        let bad = |cal: Value| validate_physiology_calibration(&obj(json!({"physiology_calibration": cal}))).is_err();
        assert!(bad(json!({"nope": 1}))); // unknown key
        assert!(bad(json!({"hunger_awake_per_hour": -1}))); // negative
        assert!(bad(json!({"hunger_awake_per_hour": "fast"}))); // not a number
        assert!(bad(json!({"hunger_awake_per_hour": true}))); // bool is not a number here
        assert!(bad(json!({"dopamine_half_life_minutes": 0}))); // must be positive
        assert!(bad(json!({"resolution_half_life_divisor": 0.5}))); // must be >= 1
        assert!(bad(json!({"cortisol_rise_half_life_minutes": 60}))); // decay < rise
        assert!(bad(json!({"adrenaline_decay_half_life_minutes": 1}))); // decay < rise
        assert!(bad(json!({"shock_ceiling_multiplier": 0})));
        assert!(bad(json!({"shock_ceiling_multiplier": 11})));
        assert!(bad(json!({"exhaustion_onset_load": 101})));
        assert!(bad(json!({"excitation_transfer_gain": 1.5})));
        assert!(bad(json!({"tactile_excitation_gain": 2})));
        assert!(bad(json!({"orgasm_threshold": 0})));
        assert!(bad(json!({"orgasm_threshold": 101})));
        assert!(validate_physiology_calibration(&obj(json!({"physiology_calibration": "rates"}))).is_err());
        // Falsy non-dict values fall back to defaults, like Python's `or {}`.
        assert!(validate_physiology_calibration(&obj(json!({"physiology_calibration": null}))).is_ok());
        assert!(validate_physiology_calibration(&obj(json!({"physiology_calibration": 0}))).is_ok());
    }

    // -- hormones -------------------------------------------------------------

    fn tick<'a>(
        history: &'a mut JsonObject,
        calibration: &'a HashMap<String, f64>,
        clock_state: bool,
        elapsed_minutes: f64,
    ) -> HormoneTick<'a> {
        HormoneTick {
            history,
            hormone_targets: HashMap::new(),
            clock_state,
            elapsed_minutes,
            calibration,
            recovery_scale: 1.0,
        }
    }

    #[test]
    fn advance_hormone_explicit_elapsed_uses_target_as_start() {
        let cal = validate_physiology_calibration(&obj(json!({}))).unwrap();
        let mut history = obj(json!({"hormones": {"dopamine": 10}}));
        let mut t = tick(&mut history, &cal, false, 15.0);
        // interval target 60, previous 10, one half-life -> 60 + (10-60)*0.5 = 35
        let v = advance_hormone(&mut t, "dopamine", 60.0, "dopamine_half_life_minutes", None).unwrap();
        assert_eq!(v, 35.0);
        assert_eq!(t.hormone_targets["dopamine"], 60.0);
    }

    #[test]
    fn advance_hormone_clock_state_uses_previous_target() {
        let cal = validate_physiology_calibration(&obj(json!({}))).unwrap();
        let mut history = obj(json!({"hormones": {"dopamine": 80}, "hormone_targets": {}}));
        let mut t = tick(&mut history, &cal, true, 15.0);
        // No recorded target -> resting 25 is the interval target; previous 80
        // decays one half-life: 25 + (80-25)*0.5 = 52.5
        let v = advance_hormone(&mut t, "dopamine", 60.0, "dopamine_half_life_minutes", None).unwrap();
        assert_eq!(v, 52.5);
    }

    #[test]
    fn advance_hormone_cortisol_uses_rise_key_and_top_level_history() {
        let cal = validate_physiology_calibration(&obj(json!({}))).unwrap();
        let mut history = obj(json!({"cortisol": 15}));
        let mut t = tick(&mut history, &cal, false, 15.0);
        // Rise: 15 -> 80 over one 15-min rise half-life = 15 + 65*0.5 = 47.5
        let v = advance_hormone(
            &mut t,
            "cortisol",
            80.0,
            "cortisol_decay_half_life_minutes",
            Some("cortisol_rise_half_life_minutes"),
        )
        .unwrap();
        assert_eq!(v, 47.5);

        // Falling target picks the decay key instead.
        let mut history2 = obj(json!({"cortisol": 80}));
        let mut t2 = tick(&mut history2, &cal, false, 45.0);
        let v2 = advance_hormone(
            &mut t2,
            "cortisol",
            15.0,
            "cortisol_decay_half_life_minutes",
            Some("cortisol_rise_half_life_minutes"),
        )
        .unwrap();
        assert_eq!(v2, 15.0 + 65.0 * 0.5); // 47.5 via the 45-min decay half-life
    }

    #[test]
    fn advance_hormone_unknown_hormone_or_key() {
        let cal = validate_physiology_calibration(&obj(json!({}))).unwrap();
        let mut history = obj(json!({}));
        let mut t = tick(&mut history, &cal, false, 1.0);
        assert!(advance_hormone(&mut t, "melatonin2", 1.0, "x", None).is_err());
        let mut t2 = tick(&mut history, &cal, false, 1.0);
        assert!(advance_hormone(&mut t2, "dopamine", 1.0, "no_such_key", None).is_err());
    }

    // -- event clock ----------------------------------------------------------

    #[test]
    fn parse_event_time_requires_timezone_and_normalizes_utc() {
        let dt = parse_event_time("2024-03-01T12:00:00+02:00").unwrap();
        assert_eq!(dt.to_rfc3339(), "2024-03-01T10:00:00+00:00");
        assert_eq!(
            parse_event_time("2024-03-01T12:00:00Z").unwrap(),
            parse_event_time("2024-03-01T14:00:00+02:00").unwrap()
        );
        assert_eq!(
            parse_event_time("2024-03-01 14:00:00+02:00").unwrap(),
            parse_event_time("2024-03-01T12:00:00Z").unwrap()
        );
        assert_eq!(
            parse_event_time("2024-03-01T14:00:00+0200").unwrap(),
            parse_event_time("2024-03-01T12:00:00Z").unwrap()
        );
        assert!(parse_event_time("2024-03-01T12:00:00").is_err());
        assert!(parse_event_time("2024-03-01").is_err());
        assert!(parse_event_time("not a timestamp").is_err());
    }

    #[test]
    fn event_clock_first_event_and_sequence() {
        let (ms, patch) = event_clock(
            &obj(json!({"event_at": "2024-01-01T00:00:00Z"})),
            &obj(json!({})),
        )
        .unwrap();
        assert_eq!(ms, 0.0);
        assert_eq!(patch["last_event_at"], "2024-01-01T00:00:00+00:00");
        assert_eq!(patch["event_sequence"], 1);
    }

    #[test]
    fn event_clock_elapsed_between_timestamps() {
        let history = obj(json!({
            "last_event_at": "2024-01-01T00:00:00+00:00",
            "event_sequence": 1
        }));
        let (ms, patch) = event_clock(
            &obj(json!({"event_at": "2024-01-01T00:30:00Z"})),
            &history,
        )
        .unwrap();
        assert_eq!(ms, 1_800_000.0);
        assert_eq!(patch["event_sequence"], 2);
        assert_eq!(patch["last_event_at"], "2024-01-01T00:30:00+00:00");
    }

    #[test]
    fn event_clock_errors() {
        // event_at combined with elapsed_ms.
        assert!(event_clock(
            &obj(json!({"event_at": "2024-01-01T00:00:00Z", "elapsed_ms": 5})),
            &obj(json!({}))
        )
        .is_err());
        // Earlier than the last processed event.
        let history = obj(json!({"last_event_at": "2024-01-02T00:00:00Z"}));
        assert!(event_clock(
            &obj(json!({"event_at": "2024-01-01T00:00:00Z"})),
            &history
        )
        .is_err());
        // Continuing timestamped history without event_at.
        assert!(event_clock(&obj(json!({})), &history).is_err());
    }

    #[test]
    fn event_clock_explicit_elapsed_and_zero() {
        let (ms, patch) = event_clock(&obj(json!({"elapsed_ms": 5000.0})), &obj(json!({}))).unwrap();
        assert_eq!(ms, 5000.0);
        assert!(patch.is_empty());
        let (ms, patch) = event_clock(&obj(json!({})), &obj(json!({}))).unwrap();
        assert_eq!(ms, 0.0);
        assert!(patch.is_empty());
    }

    // -- time helpers ----------------------------------------------------------

    #[test]
    fn sleep_stage_boundaries() {
        assert_eq!(sleep_stage(0.0), "NREM");
        assert_eq!(sleep_stage(64.0), "NREM");
        assert_eq!(sleep_stage(65.0), "REM");
        assert_eq!(sleep_stage(154.0), "NREM");
        assert_eq!(sleep_stage(155.0), "REM");
    }

    #[test]
    fn human_duration_branches() {
        assert_eq!(human_duration(0.0), "moments");
        assert_eq!(human_duration(44.9), "moments");
        assert_eq!(human_duration(60.0), "about a minute");
        assert_eq!(human_duration(90.0), "2 minutes");
        assert_eq!(human_duration(2640.0), "44 minutes");
        assert_eq!(human_duration(2700.0), "about an hour");
        assert_eq!(human_duration(5400.0), "2 hours");
        assert_eq!(human_duration(36000.0), "about 10 hours");
        assert_eq!(human_duration(72000.0), "about a day");
        assert_eq!(human_duration(129600.0), "2 days");
        assert_eq!(human_duration(-5.0), "moments");
    }

    #[test]
    fn subjective_time_scale_factors() {
        assert_eq!(subjective_time_scale(&obj(json!({}))), 1.0);
        assert_eq!(
            subjective_time_scale(&obj(json!({"affective_state": {"emotions": {"interest": 60}}}))),
            0.7
        );
        assert_eq!(
            subjective_time_scale(&obj(json!({"autonomic_state": {"stress": 70}}))),
            1.5
        );
        assert_eq!(
            subjective_time_scale(&obj(json!({
                "autonomic_state": {"stress": 10},
                "affective_state": {"emotions": {"interest": 80, "unease": 90}}
            }))),
            1.05 // 0.7 * 1.5
        );
        // Below-threshold signals leave the scale veridical.
        assert_eq!(
            subjective_time_scale(&obj(json!({"affective_state": {"emotions": {"interest": 59.9}}}))),
            1.0
        );
    }

    // -- exported constants ----------------------------------------------------

    #[test]
    fn exported_constants_match_python() {
        assert_eq!(PLEASURE_HALF_LIFE_MINUTES, 2.0);
        assert_eq!(PHYSICAL_PAIN_HALF_LIFE_MINUTES, 2.0);
        assert_eq!(EMOTIONAL_DISTRESS_HALF_LIFE_MINUTES, 20.0);
        assert_eq!(SOMATIC_DISCOMFORT_HALF_LIFE_MINUTES, 20.0);
        assert_eq!(THERMAL_HALF_LIFE_MINUTES, 10.0);
        assert_eq!(THERMAL_BASELINE, 50.0);
        assert_eq!(SCENE_DAY_SECONDS, 86_400.0);
        assert_eq!(HORMONE_NAMES.len(), 7);
        assert_eq!(HORMONE_RESTING_LEVELS["cortisol"], 15.0);
        assert_eq!(EXPOSURE_RESPONSES["noise"].half_life_seconds, 2.0);
        assert!(EXPOSURE_RESPONSES["noise"].rises_immediately);
        assert!(!EXPOSURE_RESPONSES["cold"].rises_immediately);
        assert_eq!(GENITAL_RESPONSE_SITES["vagina"].gain, 0.55);
        assert_eq!(APPRAISAL_HALF_LIVES["interest"], SCENE_DAY_SECONDS);
        assert_eq!(FELT_EMOTION_HALF_LIVES["grief"], SCENE_DAY_SECONDS);
        assert_eq!(FELT_EMOTION_HALF_LIVES["embarrassment"], SCENE_DAY_SECONDS / 288.0);
        assert_eq!(FELT_EMOTION_HALF_LIVES.len(), APPRAISAL_HALF_LIVES.len() + 25);
        assert_eq!(PLEASURE_SUBCHANNELS.len(), 3);
        assert_eq!(APPRAISAL_SIGNALS.len(), 10);
        assert_eq!(ACTIVATION_RECOVERY_MINUTES, 1.0);
        assert_eq!(SLEEP_PULSE_HALF_LIFE_MINUTES, 2.0);
        assert_eq!(APPRAISAL_HALF_LIFE_SECONDS, 10.0);
    }
}
