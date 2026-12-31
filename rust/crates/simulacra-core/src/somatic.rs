//! Somatic cue staging and body-region mapping.
//!
//! Port of `Simulacra/scripts/golem_somatic.py`: regional sensations drive the
//! live cues and the six-zone snapshot. Works on `serde_json::Value` to mirror
//! the Python duck-typing (exact integer checks reject booleans and floats,
//! matching `type(x) is not int`).

use std::collections::{HashMap, HashSet};

use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{json, Map, Value};

use simulacra_physiology::{clamp, GENITAL_RESPONSE_SITES, THERMAL_BASELINE};

/// Coarse six-zone labels keyed by zone id.
pub const ZONE_MAP: &[(&str, &str)] = &[
    ("Z1", "Z1_Cranial_Ocular"),
    ("Z2", "Z2_Vocal_Cervical"),
    ("Z3", "Z3_Thoracic_Respiratory"),
    ("Z4", "Z4_Abdominal_Visceral"),
    ("Z5", "Z5_Pelvic_Kinesthetic"),
    ("Z6", "Z6_Peripheral_Grounding"),
];

/// Per-sense profile: residual-noticeability decay seconds, adaptation
/// seconds to a steady source, perception gain during sleep, and the neutral
/// physical quality descriptors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SenseProfile {
    pub decay_secs: f64,
    pub adaptation_secs: f64,
    pub sleep_gain: f64,
    pub qualities: &'static [&'static str],
}

/// Sense profiles in stable iteration order (sight, hearing, smell, taste, touch).
pub const SENSE_PROFILES: &[(&str, SenseProfile)] = &[
    ("sight", SenseProfile { decay_secs: 2.0, adaptation_secs: 20.0, sleep_gain: 0.0, qualities: &["light", "darkness", "contrast", "color", "motion", "pattern"] }),
    ("hearing", SenseProfile { decay_secs: 4.0, adaptation_secs: 30.0, sleep_gain: 0.35, qualities: &["tone", "voice", "rhythm", "rumble", "sharp", "muffled"] }),
    ("smell", SenseProfile { decay_secs: 18.0, adaptation_secs: 25.0, sleep_gain: 0.15, qualities: &["floral", "earthy", "smoky", "pungent", "sweet", "sour"] }),
    ("taste", SenseProfile { decay_secs: 35.0, adaptation_secs: 60.0, sleep_gain: 0.0, qualities: &["sweet", "sour", "salty", "bitter", "umami"] }),
    ("touch", SenseProfile { decay_secs: 8.0, adaptation_secs: 45.0, sleep_gain: 0.3, qualities: &["pressure", "vibration", "texture", "warmth", "cold", "movement", "gentle"] }),
];

/// Returns the profile for a sense name, if known.
pub fn sense_profile(sense: &str) -> Option<&'static SenseProfile> {
    SENSE_PROFILES
        .iter()
        .find_map(|(name, profile)| (*name == sense).then_some(profile))
}

lazy_static! {
    /// Regions refine the six coarse zones used by existing cards and snapshots.
    pub static ref SOMATIC_ZONES: Vec<(&'static str, &'static str)> = vec![
        ("Z1_Cranial_Ocular", "scalp head face forehead temple brow eyelid eye ear nose cheek jaw mouth lip tongue teeth"),
        ("Z2_Vocal_Cervical", "neck nape throat larynx"),
        ("Z3_Thoracic_Respiratory", "chest breast nipple areola sternum collarbone ribs lungs heart diaphragm shoulder_blade upper_back back"),
        ("Z4_Abdominal_Visceral", "abdomen lower_abdomen stomach gut solar_plexus flank lower_back"),
        ("Z5_Pelvic_Kinesthetic", "pelvis hip groin genitals pelvic_floor perineum clitoris labia vagina penis scrotum bladder buttock tailbone"),
        ("Z6_Peripheral_Grounding", "shoulder upper_arm elbow forearm wrist hand palm knuckle fingertip finger thumb thigh inner_thigh knee shin calf ankle foot arch heel sole toe"),
    ];

    /// region -> zone for every region in [`SOMATIC_ZONES`] (76 regions).
    pub static ref REGION_ZONE: HashMap<&'static str, &'static str> = {
        let mut map = HashMap::new();
        for (zone, regions) in SOMATIC_ZONES.iter() {
            for region in regions.split_whitespace() {
                map.insert(region, *zone);
            }
        }
        map
    };

    static ref SENSE_NAMES: HashSet<&'static str> =
        SENSE_PROFILES.iter().map(|(name, _)| *name).collect();

    static ref CUE_RE: Regex =
        Regex::new(r"^[^\W_]+(?:[ '’\-][^\W_]+)*$").expect("cue regex compiles");

    static ref REALM_RE: Regex =
        Regex::new(r"\b(I|II|III|IV|V|VI|VII|VIII|IX|X)\b").expect("realm regex compiles");
}

/// Strips an optional `left_`/`right_` laterality prefix from a region name.
pub fn strip_laterality(region: &str) -> &str {
    region
        .strip_prefix("left_")
        .or_else(|| region.strip_prefix("right_"))
        .unwrap_or(region)
}

/// Maps a region (with optional laterality prefix) to its coarse zone.
pub fn region_zone(region: &str) -> Option<&'static str> {
    REGION_ZONE.get(strip_laterality(region)).copied()
}

/// Validates a card's `sensory_sensitivity` mapping: known senses to integer
/// gains from 0 to 200. Returns the cleaned mapping.
pub fn sensory_sensitivity(card: &Value) -> Result<HashMap<String, i64>, String> {
    let settings = card.get("sensory_sensitivity").cloned().unwrap_or(Value::Object(Map::new()));
    let Some(obj) = settings.as_object() else {
        return Err("sensory_sensitivity must map known senses to integer gains from 0 to 200".to_string());
    };
    if obj.keys().any(|k| !SENSE_NAMES.contains(k.as_str())) {
        return Err("sensory_sensitivity must map known senses to integer gains from 0 to 200".to_string());
    }
    let mut out = HashMap::new();
    for (sense, value) in obj {
        // `type(value) is int` rejects booleans and floats in Python.
        let Some(gain) = value.as_i64() else {
            return Err("sensory_sensitivity must map known senses to integer gains from 0 to 200".to_string());
        };
        if !(0..=200).contains(&gain) {
            return Err("sensory_sensitivity must map known senses to integer gains from 0 to 200".to_string());
        }
        out.insert(sense.clone(), gain);
    }
    Ok(out)
}

/// Validates one sensory observation. Returns
/// `(intensity, quality, deduplicated casefolded cues)`.
pub fn sensory_sample(
    observation: &Value,
    path: &str,
    qualities: &HashSet<&str>,
    extra: &[&str],
) -> Result<(i64, Option<String>, Vec<String>), String> {
    let Some(obj) = observation.as_object() else {
        return Err(format!("{path} requires intensity and accepts only documented observation fields"));
    };
    let mut allowed: HashSet<&str> = HashSet::from(["intensity", "quality", "cues"]);
    allowed.extend(extra.iter().copied());
    if obj.keys().any(|k| !allowed.contains(k.as_str())) {
        return Err(format!("{path} requires intensity and accepts only documented observation fields"));
    }
    let intensity = match observation.get("intensity") {
        Some(v) => v
            .as_i64()
            .filter(|n| (0..=100).contains(n))
            .ok_or_else(|| format!("{path}.intensity must be an integer from 0 to 100"))?,
        None => return Err(format!("{path}.intensity must be an integer from 0 to 100")),
    };
    let quality = match observation.get("quality") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if qualities.contains(s.as_str()) => Some(s.clone()),
        Some(_) => {
            let names: Vec<&str> = {
                let mut v: Vec<&str> = qualities.iter().copied().collect();
                v.sort_unstable();
                v
            };
            return Err(format!("{path}.quality must be one of {}", names.join(", ")));
        }
    };
    let cues_val = observation.get("cues").cloned().unwrap_or(Value::Array(vec![]));
    let Some(cues_arr) = cues_val.as_array() else {
        return Err(format!("{path}.cues accepts up to three short sensory names"));
    };
    if cues_arr.len() > 3 {
        return Err(format!("{path}.cues accepts up to three short sensory names"));
    }
    let mut cleaned: Vec<String> = Vec::new();
    for cue in cues_arr {
        let Some(cue_str) = cue.as_str() else {
            return Err(format!("{path}.cues accepts up to three short sensory names"));
        };
        let stripped = cue_str.trim();
        if !(1..=48).contains(&stripped.chars().count()) || !CUE_RE.is_match(stripped) {
            return Err(format!("{path}.cues accepts up to three short sensory names"));
        }
        let folded = stripped.to_lowercase();
        if !cleaned.contains(&folded) {
            cleaned.push(folded);
        }
    }
    Ok((intensity, quality, cleaned))
}

/// Result of [`advance_senses`]: updated traces, current perceptions, the
/// combined flavor channel, and freshly noticed cues.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdvancedSenses {
    pub traces: Map<String, Value>,
    pub perceptions: Map<String, Value>,
    pub flavor: Option<Value>,
    pub fresh_cues: Vec<String>,
}

/// Advance sensory traces before applying observations at this tick.
///
/// `observations` maps sense names to observation objects, `previous` holds
/// the prior traces (optionally including `food_aroma`), and `provenance`
/// identifies the source event of new observations.
pub fn advance_senses(
    observations: &Value,
    previous: &Value,
    elapsed_seconds: f64,
    sensitivity: &HashMap<String, i64>,
    provenance: &Value,
    asleep: bool,
) -> Result<AdvancedSenses, String> {
    let obs_obj = observations.as_object().ok_or_else(|| {
        "senses must map sight, hearing, smell, taste, or touch to observations".to_string()
    })?;
    if obs_obj.keys().any(|k| !SENSE_NAMES.contains(k.as_str())) {
        return Err("senses must map sight, hearing, smell, taste, or touch to observations".to_string());
    }
    let prev_obj = previous.as_object().cloned().unwrap_or_default();

    let mut traces = Map::new();
    let mut perceptions = Map::new();
    let mut fresh_cues: Vec<String> = Vec::new();

    for (sense, profile) in SENSE_PROFILES.iter() {
        let old = prev_obj
            .get(*sense)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut contact: Map<String, Value> = Map::new();
        for key in ["region", "contact"] {
            if let Some(v) = old.get(key) {
                contact.insert(key.to_string(), v.clone());
            }
        }
        let source = old.get("source").and_then(Value::as_f64).unwrap_or(0.0);
        let quality = old.get("quality").and_then(Value::as_str).map(str::to_string);
        let cues: Vec<String> = old
            .get("cues")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let sustained = old.get("sustained").and_then(Value::as_bool).unwrap_or(false);

        let floor = if sustained { source * 0.25 } else { 0.0 };
        let half_life = if sustained { profile.adaptation_secs } else { profile.decay_secs };
        let old_level = old.get("level").and_then(Value::as_f64).unwrap_or(0.0);
        let mut level = floor + (old_level - floor) * 2f64.powf(-elapsed_seconds / half_life);

        let mut new_observation = false;
        let mut new_contact: Map<String, Value> = Map::new();
        let mut new_quality = quality.clone();
        let mut new_cues = cues.clone();
        let mut new_source = source as i64;
        let mut new_sustained = sustained;

        if let Some(observation) = obs_obj.get(*sense) {
            let mut extra: Vec<&str> = vec!["sustained"];
            if *sense == "taste" {
                extra.push("aroma");
            }
            if *sense == "touch" {
                extra.push("region");
                extra.push("contact");
            }
            let qualities: HashSet<&str> = profile.qualities.iter().copied().collect();
            let (intensity, sampled_quality, sampled_cues) =
                sensory_sample(observation, &format!("senses.{sense}"), &qualities, &extra)?;

            if *sense == "touch" {
                let region = observation
                    .get("region")
                    .and_then(Value::as_str)
                    .unwrap_or("skin");
                if region != "skin" && REGION_ZONE.get(strip_laterality(region)).is_none() {
                    return Err("senses.touch.region must name a known body region".to_string());
                }
                let kind = observation
                    .get("contact")
                    .and_then(Value::as_str)
                    .unwrap_or("unspecified");
                if !["person", "object", "unspecified"].contains(&kind) {
                    return Err("senses.touch.contact must be person, object, or unspecified".to_string());
                }
                new_contact.insert("region".to_string(), Value::String(region.to_string()));
                new_contact.insert("contact".to_string(), Value::String(kind.to_string()));
            }
            let continuous = match observation.get("sustained") {
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| format!("senses.{sense}.sustained must be a boolean"))?,
                None => false,
            };
            let same_contact =
                intensity as f64 == source && sampled_quality == quality && new_contact == contact;
            if !(sustained && continuous && same_contact) {
                level = intensity as f64;
            }
            new_observation = !(sustained && continuous && same_contact && sampled_cues == cues);
            if *sense == "touch"
                && same_contact
                && sampled_cues == cues
                && provenance.get("event_id").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
            {
                let prior = old.get("provenance").and_then(Value::as_object);
                if prior.and_then(|p| p.get("event_id")).and_then(Value::as_str)
                    == provenance.get("event_id").and_then(Value::as_str)
                    && prior.and_then(|p| p.get("at")) == provenance.get("at")
                {
                    new_observation = false;
                }
            }
            contact = new_contact.clone();
            new_source = intensity;
            new_quality = sampled_quality;
            new_sustained = continuous;
            new_cues = sampled_cues;
        }

        if level < 0.5 {
            continue;
        }
        let origin = if new_observation {
            Some(provenance.clone())
        } else {
            old.get("provenance").cloned()
        };

        let mut trace = Map::new();
        trace.insert("source".to_string(), Value::from(new_source));
        trace.insert("level".to_string(), Value::from(level));
        // Python always stores the quality channel in traces, even when null.
        trace.insert(
            "quality".to_string(),
            new_quality.clone().map(Value::String).unwrap_or(Value::Null),
        );
        trace.insert("sustained".to_string(), Value::Bool(new_sustained));
        for (k, v) in &contact {
            trace.insert(k.clone(), v.clone());
        }
        if !new_cues.is_empty() {
            trace.insert(
                "cues".to_string(),
                Value::Array(new_cues.iter().map(|c| Value::String(c.clone())).collect()),
            );
        }
        if let Some(o) = &origin {
            if !o.is_null() {
                trace.insert("provenance".to_string(), o.clone());
            }
        }
        traces.insert(sense.to_string(), Value::Object(trace));

        let gain = sensitivity.get(*sense).copied().unwrap_or(100) as f64 / 100.0
            * if asleep { profile.sleep_gain } else { 1.0 };
        let intensity = clamp(level * gain, 0, 100);
        if intensity >= 5 {
            let mut perception = Map::new();
            perception.insert("intensity".to_string(), Value::from(intensity));
            for (k, v) in &contact {
                perception.insert(k.clone(), v.clone());
            }
            if let Some(q) = &new_quality {
                perception.insert("quality".to_string(), Value::String(q.clone()));
            }
            if !new_cues.is_empty() {
                perception.insert(
                    "cues".to_string(),
                    Value::Array(new_cues.iter().map(|c| Value::String(c.clone())).collect()),
                );
            }
            if let Some(o) = &origin {
                if !o.is_null() {
                    perception.insert("provenance".to_string(), o.clone());
                }
            }
            if *sense == "touch" && new_observation {
                perception.insert("new_contact".to_string(), Value::Bool(true));
            }
            if new_observation {
                fresh_cues.extend(new_cues.iter().cloned());
            }
            perceptions.insert(sense.to_string(), Value::Object(perception));
        }
    }

    // A new mouth sample supersedes its previous aroma. Ambient smells run on
    // their own trace and are never mixed into a food sample.
    let smell_profile = sense_profile("smell").expect("smell profile exists");
    let (aroma_level, aroma_quality, aroma_cues, aroma_origin): (f64, Option<String>, Vec<String>, Option<Value>) =
        if let Some(taste_obs) = obs_obj.get("taste") {
            let aroma = taste_obs
                .get("aroma")
                .cloned()
                .unwrap_or_else(|| json!({"intensity": 0}));
            let qualities: HashSet<&str> = smell_profile.qualities.iter().copied().collect();
            let (level, quality, cues) = sensory_sample(&aroma, "senses.taste.aroma", &qualities, &[])?;
            (level as f64, quality, cues, Some(provenance.clone()))
        } else {
            let aroma = prev_obj
                .get("food_aroma")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let level = aroma.get("level").and_then(Value::as_f64).unwrap_or(0.0)
                * 2f64.powf(-elapsed_seconds / smell_profile.decay_secs);
            let quality = aroma.get("quality").and_then(Value::as_str).map(str::to_string);
            let cues = aroma
                .get("cues")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            (level, quality, cues, aroma.get("provenance").cloned())
        };

    let mut flavor: Option<Value> = None;
    if aroma_level >= 0.5 {
        let mut aroma_trace = Map::new();
        aroma_trace.insert("level".to_string(), Value::from(aroma_level));
        if let Some(q) = &aroma_quality {
            aroma_trace.insert("quality".to_string(), Value::String(q.clone()));
        }
        if !aroma_cues.is_empty() {
            aroma_trace.insert(
                "cues".to_string(),
                Value::Array(aroma_cues.iter().map(|c| Value::String(c.clone())).collect()),
            );
        }
        if let Some(o) = &aroma_origin {
            if !o.is_null() {
                aroma_trace.insert("provenance".to_string(), o.clone());
            }
        }
        traces.insert("food_aroma".to_string(), Value::Object(aroma_trace));

        if !asleep {
            let sensed_aroma = clamp(
                aroma_level * sensitivity.get("smell").copied().unwrap_or(100) as f64 / 100.0,
                0,
                100,
            );
            let taste = perceptions.get("taste").and_then(Value::as_object);
            // Basic tastes and aroma contribute separately on a bounded scale.
            let taste_intensity = taste
                .and_then(|t| t.get("intensity"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as f64;
            let strength = clamp(0.45 * taste_intensity + 0.55 * sensed_aroma as f64, 0, 100);
            if strength >= 5 {
                let mut flavor_map = Map::new();
                flavor_map.insert("intensity".to_string(), Value::from(strength));
                flavor_map.insert("taste_intensity".to_string(), Value::from(taste_intensity as i64));
                flavor_map.insert("aroma_intensity".to_string(), Value::from(sensed_aroma));
                let mut origins = Map::new();
                if let Some(p) = taste.and_then(|t| t.get("provenance")) {
                    origins.insert("taste".to_string(), p.clone());
                }
                if sensed_aroma >= 5 {
                    if let Some(o) = &aroma_origin {
                        if !o.is_null() {
                            origins.insert("aroma".to_string(), o.clone());
                        }
                    }
                }
                if !origins.is_empty() {
                    flavor_map.insert("provenance".to_string(), Value::Object(origins));
                }
                if let Some(q) = taste.and_then(|t| t.get("quality")) {
                    flavor_map.insert("taste_quality".to_string(), q.clone());
                }
                if sensed_aroma >= 5 {
                    if let Some(q) = &aroma_quality {
                        flavor_map.insert("aroma_quality".to_string(), Value::String(q.clone()));
                    }
                    if !aroma_cues.is_empty() {
                        flavor_map.insert(
                            "aroma_cues".to_string(),
                            Value::Array(aroma_cues.iter().map(|c| Value::String(c.clone())).collect()),
                        );
                        if obs_obj.contains_key("taste") {
                            fresh_cues.extend(aroma_cues.iter().cloned());
                        }
                    }
                }
                flavor = Some(Value::Object(flavor_map));
            }
        }
    }

    // Deduplicate fresh cues, preserving first-seen order.
    let mut seen = HashSet::new();
    fresh_cues.retain(|c| seen.insert(c.clone()));

    Ok(AdvancedSenses { traces, perceptions, flavor, fresh_cues })
}

/// Extracts a roman numeral (I..X) from a focus string; defaults to "X".
pub fn parse_realm_num(focus_str: &str) -> String {
    REALM_RE
        .captures(&focus_str.to_string())
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
        .unwrap_or_else(|| "X".to_string())
}

/// A localized sensation: (region, sensation, intensity).
pub type BodySignal = (String, String, i64);

/// Localizes this tick's two response levels, preserving the coarse pelvic signal.
pub fn arousal_sensations(arousal: i64, sexual_arousal: i64, sites: &[String]) -> Vec<BodySignal> {
    let mut out = Vec::new();
    // General autonomic activation can be felt after exertion or alarm.
    out.push(("heart".to_string(), "noticeable heartbeat".to_string(), clamp(0.8 * (arousal as f64 - 45.0), 0, 100)));
    out.push(("diaphragm".to_string(), "quicker breathing".to_string(), clamp(0.55 * (arousal as f64 - 50.0), 0, 100)));
    if sexual_arousal <= 0 {
        return out;
    }
    out.push(("pelvis".to_string(), "arousal".to_string(), sexual_arousal));
    // Thresholds keep a faint response local. Intensities are simulation scales.
    let shared: [(&str, &str, i64, f64); 5] = [
        ("pelvic_floor", "tension", 10, 0.65),
        ("perineum", "fullness", 18, 0.50),
        ("lower_abdomen", "warmth", 25, 0.55),
        ("inner_thigh", "tension", 45, 0.45),
        ("nipple", "sensitivity", 55, 0.45),
    ];
    for (region, sensation, threshold, gain) in shared {
        out.push((
            region.to_string(),
            sensation.to_string(),
            clamp((sexual_arousal - threshold) as f64 * gain, 0, 100),
        ));
    }
    for region in sites {
        if let Some(site) = GENITAL_RESPONSE_SITES.get(region.as_str()) {
            out.push((
                region.clone(),
                site.sensation.to_string(),
                clamp((sexual_arousal as f64 - site.offset) * site.gain, 0, 100),
            ));
        }
    }
    out
}

/// Maps only the contacted site. A legacy scalar has no location.
pub fn tactile_sensations(
    touch: Option<&Value>,
    legacy_contact: i64,
    comfort: i64,
) -> Vec<BodySignal> {
    let mut out = Vec::new();
    if let Some(touch) = touch {
        if let Some(t) = touch.as_object() {
            let region = t.get("region").and_then(Value::as_str).unwrap_or("skin").to_string();
            let quality = t.get("quality").and_then(Value::as_str).unwrap_or("contact").to_string();
            let intensity = t.get("intensity").and_then(Value::as_i64).unwrap_or(0);
            out.push((region.clone(), quality.clone(), intensity));
            if comfort > 0 && quality != "warmth" {
                out.push((region.clone(), "warmth".to_string(), clamp(0.5 * comfort as f64, 0, 100)));
            }
            if comfort > 0 {
                out.push((region, "easing tension".to_string(), clamp(0.35 * comfort as f64, 0, 100)));
            }
            return out;
        }
    }
    if legacy_contact > 0 {
        out.push(("skin".to_string(), "contact".to_string(), clamp(legacy_contact as f64, 0, 100)));
    }
    out
}

/// Diffuse surface layer: skin registers core warmth or chill.
pub fn thermal_sensations(body_temperature: f64) -> Vec<BodySignal> {
    let delta = body_temperature - THERMAL_BASELINE;
    let mut out = Vec::new();
    if delta >= 10.0 {
        out.push(("skin".to_string(), "warmth".to_string(), clamp(delta, 0, 100)));
    } else if delta <= -10.0 {
        out.push(("skin".to_string(), "chill".to_string(), clamp(-delta, 0, 100)));
    }
    out
}

/// A mapped somatic body: location -> (sensation -> intensity).
pub type SomaticMap = HashMap<String, HashMap<String, Value>>;

fn apply_somatic_observation(
    regions: &mut SomaticMap,
    location: &str,
    sensations: &Value,
    mut warnings: Option<&mut Vec<String>>,
) -> Result<(), String> {
    if !location_is_known(location) {
        let msg = format!("Unknown somatic region ignored: {location}");
        return match warnings.as_mut() {
            Some(w) => {
                w.push(msg);
                Ok(())
            }
            None => Err(format!("Unknown somatic region: {location}")),
        };
    }
    let Some(sens_map) = sensations.as_object() else {
        let msg = format!("somatic_map.{location} ignored: must map sensation names to intensities");
        return match warnings.as_mut() {
            Some(w) => {
                w.push(msg);
                Ok(())
            }
            None => Err(format!("Each somatic region must map sensation names to intensities")),
        };
    };
    for (name, value) in sens_map {
        let valid = name.trim().len() > 0
            && value.as_i64().is_some_and(|n| (0..=100).contains(&n));
        if !valid {
            let msg = format!(
                "somatic_map.{location}.{name} ignored: needs a name and integer intensity from 0 to 100"
            );
            match warnings.as_mut() {
                Some(w) => {
                    w.push(msg);
                    continue;
                }
                None => return Err("A sensation requires a name and integer intensity from 0 to 100".to_string()),
            }
        }
        let intensity = value.as_i64().unwrap();
        if intensity > 0 {
            regions
                .entry(location.to_string())
                .or_default()
                .insert(name.clone(), value.clone());
        } else if let Some(entry) = regions.get_mut(location) {
            entry.remove(name);
        }
    }
    Ok(())
}

fn location_is_known(location: &str) -> bool {
    location == "skin" || location == "whole_body" || region_zone(location).is_some()
}

/// Strict variant of [`somatic_map_lenient`]: malformed scene observations
/// fail the whole tick with an error.
pub fn somatic_map(stimulus: &Value, body_signals: &[BodySignal]) -> Result<SomaticMap, String> {
    somatic_map_impl(stimulus, body_signals, None)
}

/// Lenient variant: malformed scene observations are dropped with a recorded
/// warning instead of failing the whole tick.
pub fn somatic_map_lenient(
    stimulus: &Value,
    body_signals: &[BodySignal],
    warnings: &mut Vec<String>,
) -> SomaticMap {
    somatic_map_impl(stimulus, body_signals, Some(warnings)).expect("lenient mode never errors")
}

fn somatic_map_impl(
    stimulus: &Value,
    body_signals: &[BodySignal],
    mut warnings: Option<&mut Vec<String>>,
) -> Result<SomaticMap, String> {
    let mut regions: SomaticMap = HashMap::new();
    for (region, sensation, intensity) in body_signals {
        if *intensity != 0 {
            regions
                .entry(region.clone())
                .or_default()
                .insert(sensation.clone(), Value::from(*intensity));
        }
    }
    let observations = stimulus.get("somatic_map").cloned().unwrap_or(Value::Object(Map::new()));
    let Some(obs_obj) = observations.as_object() else {
        return match warnings.as_deref_mut() {
            Some(w) => {
                w.push("somatic_map ignored: must map body regions to sensations".to_string());
                Ok(regions.into_iter().filter(|(_, v)| !v.is_empty()).collect())
            }
            None => Err("somatic_map must map body regions to sensations".to_string()),
        };
    };
    for (location, sensations) in obs_obj {
        apply_somatic_observation(&mut regions, location, sensations, warnings.as_mut().map(|w| &mut **w))?;
    }
    Ok(regions.into_iter().filter(|(_, v)| !v.is_empty()).collect())
}

/// Chooses salient sensations across distinct zones, retaining laterality.
///
/// Returns `(cues, zones)`: up to two cue strings and the ordered list of
/// zones they cover (padded with the resting Z3/Z6 zones when fewer than two).
pub fn body_cues(
    mapped_body: &SomaticMap,
    recent: &HashSet<String>,
    excluded: &HashSet<String>,
    observations: &Value,
) -> (Vec<String>, Vec<String>) {
    let obs_obj = observations.as_object().cloned().unwrap_or_default();
    let mut candidates: Vec<(i64, String, Option<&'static str>, String)> = Vec::new();
    for (region, sensations) in mapped_body {
        let zone = region_zone(region);
        for (sensation, intensity_val) in sensations {
            let Some(intensity) = intensity_val.as_i64() else { continue };
            // Low background fatigue or discomfort can remain on the map quietly.
            if zone.is_none()
                && intensity < 20
                && !obs_obj
                    .get(region)
                    .and_then(Value::as_object)
                    .is_some_and(|o| o.contains_key(sensation))
            {
                continue;
            }
            let site = region.replace('_', " ");
            let cue = format!("{sensation} ({site})");
            candidates.push((intensity, cue, zone, sensation.clone()));
        }
    }
    // Within a similar intensity range, rotate away from recently emitted cues.
    candidates.sort_by(|a, b| {
        let bucket = |i: i64| -(i.div_euclid(10));
        bucket(a.0).cmp(&bucket(b.0))
            .then(recent.contains(&a.1).cmp(&recent.contains(&b.1)))
            .then(b.0.cmp(&a.0))
            .then(a.1.cmp(&b.1))
    });
    let mut cues: Vec<String> = Vec::new();
    let mut zones: Vec<&'static str> = Vec::new();
    let mut selected_sites: HashSet<Option<&'static str>> = HashSet::new();
    for (_, cue, zone, sensation) in &candidates {
        if let Some(z) = zone {
            if !zones.contains(z) {
                zones.push(z);
            }
        }
        if cues.len() < 2
            && !selected_sites.contains(zone)
            && !excluded.contains(cue)
            && !excluded.contains(sensation)
        {
            cues.push(cue.clone());
            selected_sites.insert(*zone);
        }
    }
    // Quiet breathing and contact with support provide two zones at rest.
    for zone in [ZONE_MAP[2].1, ZONE_MAP[5].1] {
        if zones.len() < 2 && !zones.contains(&zone) {
            zones.push(zone);
        }
    }
    (cues, zones.iter().map(|z| z.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn qualities_of(sense: &str) -> HashSet<&'static str> {
        sense_profile(sense).unwrap().qualities.iter().copied().collect()
    }

    #[test]
    fn zone_map_has_six_zones() {
        assert_eq!(ZONE_MAP.len(), 6);
        assert_eq!(ZONE_MAP[0], ("Z1", "Z1_Cranial_Ocular"));
        assert_eq!(ZONE_MAP[5], ("Z6", "Z6_Peripheral_Grounding"));
    }

    #[test]
    fn sense_profiles_cover_five_senses() {
        let names: Vec<&str> = SENSE_PROFILES.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["sight", "hearing", "smell", "taste", "touch"]);
        assert_eq!(sense_profile("smell").unwrap().decay_secs, 18.0);
        assert_eq!(sense_profile("taste").unwrap().sleep_gain, 0.0);
        assert!(sense_profile("kinesthetic").is_none());
    }

    #[test]
    fn region_zone_covers_all_regions() {
        assert_eq!(REGION_ZONE.len(), 76);
        assert_eq!(region_zone("heart"), Some("Z3_Thoracic_Respiratory"));
        assert_eq!(region_zone("left_eye"), Some("Z1_Cranial_Ocular"));
        assert_eq!(region_zone("right_penis"), Some("Z5_Pelvic_Kinesthetic"));
        assert_eq!(region_zone("skin"), None);
        assert_eq!(region_zone("elbow"), Some("Z6_Peripheral_Grounding"));
    }

    #[test]
    fn sensory_sensitivity_validates_gains() {
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": {"sight": 120}})).is_ok());
        assert!(sensory_sensitivity(&json!({})).unwrap().is_empty());
        // Unknown sense rejected.
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": {"ESP": 100}})).is_err());
        // Out of range rejected.
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": {"sight": 201}})).is_err());
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": {"sight": -1}})).is_err());
        // Float rejected (Python `type(x) is not int`).
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": {"sight": 100.0}})).is_err());
        // Boolean rejected.
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": {"sight": true}})).is_err());
        // Non-object rejected.
        assert!(sensory_sensitivity(&json!({"sensory_sensitivity": [1, 2]})).is_err());
    }

    #[test]
    fn sensory_sample_checks_intensity_quality_cues() {
        let q = qualities_of("sight");
        let ok = sensory_sample(&json!({"intensity": 55, "quality": "light", "cues": ["Sun glare", "sun glare", "heat"] }), "senses.sight", &q, &[]).unwrap();
        assert_eq!(ok.0, 55);
        assert_eq!(ok.1.as_deref(), Some("light"));
        // Deduplicated + casefolded.
        assert_eq!(ok.2, vec!["sun glare".to_string(), "heat".to_string()]);

        assert!(sensory_sample(&json!({"intensity": 101}), "s", &q, &[]).is_err());
        assert!(sensory_sample(&json!({"intensity": -1}), "s", &q, &[]).is_err());
        assert!(sensory_sample(&json!({"intensity": 50.5}), "s", &q, &[]).is_err());
        assert!(sensory_sample(&json!({"intensity": 50, "quality": "loud"}), "s", &q, &[]).is_err());
        // Unknown extra field rejected.
        assert!(sensory_sample(&json!({"intensity": 50, "mood": "x"}), "s", &q, &[]).is_err());
        // Too many cues rejected.
        assert!(sensory_sample(&json!({"intensity": 50, "cues": ["a", "b", "c", "d"]}), "s", &q, &[]).is_err());
        // Bad cue shape rejected (digits-only is fine; leading digit ok, but underscore not).
        assert!(sensory_sample(&json!({"intensity": 50, "cues": ["bad_cue"]}), "s", &q, &[]).is_err());
        // Extra fields allowed when documented.
        assert!(sensory_sample(&json!({"intensity": 50, "sustained": true}), "s", &q, &["sustained"]).is_ok());
        assert!(sensory_sample(&json!({"intensity": 50, "sustained": true}), "s", &q, &[]).is_err());
    }

    #[test]
    fn advance_senses_rejects_unknown_sense() {
        let prev = json!({});
        let err = advance_senses(&json!({"ESP": {"intensity": 10}}), &prev, 1.0, &HashMap::new(), &json!({}), false);
        assert!(err.is_err());
        let err = advance_senses(&json!([1, 2]), &prev, 1.0, &HashMap::new(), &json!({}), false);
        assert!(err.is_err());
    }

    #[test]
    fn advance_senses_applies_observation_and_perceives_above_threshold() {
        let obs = json!({"sight": {"intensity": 80, "quality": "light", "cues": ["glare"]}});
        let out = advance_senses(&obs, &json!({}), 0.0, &HashMap::new(), &json!({"event_id": "e1", "at": "t1"}), false).unwrap();
        let sight = out.perceptions.get("sight").expect("sight perceived");
        assert_eq!(sight["intensity"], json!(80));
        assert_eq!(sight["quality"], json!("light"));
        assert_eq!(out.fresh_cues, vec!["glare".to_string()]);
        let trace = out.traces.get("sight").unwrap();
        assert_eq!(trace["source"], json!(80));
        assert_eq!(trace["provenance"]["event_id"], json!("e1"));
    }

    #[test]
    fn advance_senses_decays_below_perception_floor() {
        // Level decays with the sense's decay half-life; below 0.5 the trace drops,
        // and perception requires clamped intensity >= 5.
        let prev = json!({"hearing": {"source": 60, "level": 60.0, "sustained": false}});
        let out = advance_senses(&json!({}), &prev, 4.0, &HashMap::new(), &json!({}), false).unwrap();
        let trace = out.traces.get("hearing").unwrap();
        // One half-life (4s) at decay 4 -> level 30.
        assert!((trace["level"].as_f64().unwrap() - 30.0).abs() < 1e-9);
        assert_eq!(out.perceptions.get("hearing").unwrap()["intensity"], json!(30));

        let out = advance_senses(&json!({}), &prev, 100.0, &HashMap::new(), &json!({}), false).unwrap();
        assert!(out.traces.get("hearing").is_none());
        assert!(out.perceptions.get("hearing").is_none());
    }

    #[test]
    fn advance_senses_sustained_source_adapts_with_floor() {
        let prev = json!({"smell": {"source": 80, "level": 80.0, "quality": "sweet", "sustained": true}});
        let obs = json!({"smell": {"intensity": 80, "quality": "sweet", "sustained": true}});
        // Sustained + same contact => level stays at the sustained floor path.
        let out = advance_senses(&obs, &prev, 25.0, &HashMap::new(), &json!({"event_id": "e2"}), false).unwrap();
        let trace = out.traces.get("smell").unwrap();
        // floor = 80*0.25 = 20; half-life = adaptation 25s; level = 20 + (80-20)*2^-1 = 50.
        assert!((trace["level"].as_f64().unwrap() - 50.0).abs() < 1e-9);
        // Same sustained contact is not a new observation.
        assert!(out.fresh_cues.is_empty());
    }

    #[test]
    fn advance_senses_touch_validates_region_and_contact() {
        let prev = json!({});
        let bad_region = json!({"touch": {"intensity": 50, "region": "elbow_of_doom"}});
        assert!(advance_senses(&bad_region, &prev, 0.0, &HashMap::new(), &json!({}), false).is_err());
        let bad_contact = json!({"touch": {"intensity": 50, "contact": "alien"}});
        assert!(advance_senses(&bad_contact, &prev, 0.0, &HashMap::new(), &json!({}), false).is_err());
        let good = json!({"touch": {"intensity": 70, "region": "left_palm", "contact": "person", "sustained": true}});
        let out = advance_senses(&good, &prev, 0.0, &HashMap::new(), &json!({"event_id": "e3"}), false).unwrap();
        let touch = out.perceptions.get("touch").unwrap();
        assert_eq!(touch["region"], json!("left_palm"));
        assert_eq!(touch["contact"], json!("person"));
        assert_eq!(touch["new_contact"], json!(true));
    }

    #[test]
    fn advance_senses_touch_replay_same_event_is_not_new() {
        let prov = json!({"event_id": "e9", "at": "t9"});
        let obs = json!({"touch": {"intensity": 60, "region": "palm", "contact": "object"}});
        let first = advance_senses(&obs, &json!({}), 0.0, &HashMap::new(), &prov, false).unwrap();
        assert_eq!(first.perceptions["touch"]["new_contact"], json!(true));
        // Second tick, same event provenance, same contact: not a new observation.
        let second = advance_senses(&obs, &json!(first.traces), 1.0, &HashMap::new(), &prov, false).unwrap();
        assert!(second.perceptions.get("touch").is_none() || second.perceptions["touch"].get("new_contact").is_none());
    }

    #[test]
    fn advance_senses_sleep_gain_reduces_perception() {
        let obs = json!({"hearing": {"intensity": 30}});
        let awake = advance_senses(&obs, &json!({}), 0.0, &HashMap::new(), &json!({}), false).unwrap();
        let asleep = advance_senses(&obs, &json!({}), 0.0, &HashMap::new(), &json!({}), true).unwrap();
        // hearing sleep_gain 0.35 -> 30*0.35 = 10.5 -> clamp 11? round(10.5)=10 (half-to-even).
        assert_eq!(awake.perceptions["hearing"]["intensity"], json!(30));
        assert_eq!(asleep.perceptions["hearing"]["intensity"], json!(10));
        // sight sleep_gain 0.0 -> nothing perceived while asleep.
        let obs = json!({"sight": {"intensity": 90}});
        let asleep = advance_senses(&obs, &json!({}), 0.0, &HashMap::new(), &json!({}), true).unwrap();
        assert!(asleep.perceptions.get("sight").is_none());
    }

    #[test]
    fn advance_senses_flavor_combines_taste_and_aroma() {
        let obs = json!({"taste": {"intensity": 80, "quality": "sweet", "aroma": {"intensity": 60, "quality": "floral", "cues": ["honey"]}}});
        let out = advance_senses(&obs, &json!({}), 0.0, &HashMap::new(), &json!({"event_id": "e4"}), false).unwrap();
        let flavor = out.flavor.expect("flavor present");
        // strength = clamp(0.45*80 + 0.55*60) = 69
        assert_eq!(flavor["intensity"], json!(69));
        assert_eq!(flavor["taste_intensity"], json!(80));
        assert_eq!(flavor["aroma_intensity"], json!(60));
        assert_eq!(flavor["taste_quality"], json!("sweet"));
        assert_eq!(flavor["aroma_quality"], json!("floral"));
        assert_eq!(flavor["aroma_cues"], json!(["honey"]));
        assert!(out.fresh_cues.contains(&"honey".to_string()));
        // food_aroma trace recorded.
        assert!(out.traces.get("food_aroma").is_some());
    }

    #[test]
    fn advance_senses_aroma_decays_without_new_taste() {
        let prev = json!({"food_aroma": {"level": 40.0, "quality": "smoky"}});
        let out = advance_senses(&json!({}), &prev, 18.0, &HashMap::new(), &json!({}), false).unwrap();
        let aroma = out.traces.get("food_aroma").unwrap();
        assert!((aroma["level"].as_f64().unwrap() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn parse_realm_num_finds_numerals() {
        assert_eq!(parse_realm_num("Realm VII vibes"), "VII");
        assert_eq!(parse_realm_num("no numeral"), "X");
        assert_eq!(parse_realm_num("chapter III"), "III");
    }

    #[test]
    fn arousal_sensations_localize_levels() {
        let signals = arousal_sensations(70, 0, &[]);
        assert_eq!(signals[0], ("heart".to_string(), "noticeable heartbeat".to_string(), 20));
        assert_eq!(signals[1], ("diaphragm".to_string(), "quicker breathing".to_string(), 11));
        assert_eq!(signals.len(), 2);

        let sites = vec!["clitoris".to_string(), "labia".to_string()];
        let signals = arousal_sensations(70, 60, &sites);
        assert!(signals.iter().any(|(r, s, i)| r == "pelvis" && s == "arousal" && *i == 60));
        assert!(signals.iter().any(|(r, s, _)| r == "pelvic_floor" && s == "tension"));
        // clitoris: (60-0)*0.9 = 54
        assert!(signals.iter().any(|(r, s, i)| r == "clitoris" && s == "fullness" && *i == 54));
        // labia: (60-10)*0.7 = 35
        assert!(signals.iter().any(|(r, s, i)| r == "labia" && s == "warmth" && *i == 35));
        // Below threshold yields zero-intensity entries (callers filter on intensity).
        let low = arousal_sensations(0, 15, &["vagina".to_string()]);
        assert!(low.iter().any(|(r, _, i)| r == "vagina" && *i == 0));
    }

    #[test]
    fn tactile_and_thermal_sensations() {
        let touch = json!({"region": "palm", "quality": "pressure", "intensity": 40});
        let signals = tactile_sensations(Some(&touch), 0, 50);
        assert_eq!(signals[0], ("palm".to_string(), "pressure".to_string(), 40));
        assert!(signals.iter().any(|(_, s, i)| s == "warmth" && *i == 25));
        assert!(signals.iter().any(|(_, s, i)| s == "easing tension" && *i == 18)); // 0.35*50 = 17.5 -> 18

        let legacy = tactile_sensations(None, 30, 0);
        assert_eq!(legacy, vec![("skin".to_string(), "contact".to_string(), 30)]);
        assert!(tactile_sensations(None, 0, 0).is_empty());

        assert_eq!(thermal_sensations(THERMAL_BASELINE + 12.0), vec![("skin".to_string(), "warmth".to_string(), 12)]);
        assert_eq!(thermal_sensations(THERMAL_BASELINE - 15.0), vec![("skin".to_string(), "chill".to_string(), 15)]);
        assert!(thermal_sensations(THERMAL_BASELINE + 5.0).is_empty());
    }

    #[test]
    fn somatic_map_merges_signals_and_observations() {
        let stimulus = json!({"somatic_map": {"stomach": {"nausea": 40}, "left_hand": {"tingle": 0, "cold": 55}, "nowhere": {"x": 5}}});
        let signals: Vec<BodySignal> = vec![("heart".to_string(), "racing".to_string(), 70)];
        // Strict mode rejects the unknown region.
        assert!(somatic_map(&stimulus, &signals).is_err());
        // Lenient mode drops it with a warning and keeps the rest.
        let mut warnings = Vec::new();
        let mapped = somatic_map_lenient(&stimulus, &signals, &mut warnings);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("nowhere"));
        assert_eq!(mapped["heart"]["racing"], json!(70));
        assert_eq!(mapped["stomach"]["nausea"], json!(40));
        // Zero intensity removes the sensation; laterality retained as key.
        assert!(mapped["left_hand"].get("tingle").is_none());
        assert_eq!(mapped["left_hand"]["cold"], json!(55));
    }

    #[test]
    fn somatic_map_strict_rejects_bad_shapes() {
        assert!(somatic_map(&json!({"somatic_map": [1]}), &[]).is_err());
        assert!(somatic_map(&json!({"somatic_map": {"skin": 5}}), &[]).is_err());
        assert!(somatic_map(&json!({"somatic_map": {"skin": {"": 5}}}), &[]).is_err());
        assert!(somatic_map(&json!({"somatic_map": {"skin": {"ache": 101}}}), &[]).is_err());
        assert!(somatic_map(&json!({"somatic_map": {"skin": {"ache": 50.5}}}), &[]).is_err());
        let ok = somatic_map(&json!({"somatic_map": {"skin": {"ache": 50}, "whole_body": {"chill": 10}}}), &[]).unwrap();
        assert_eq!(ok.len(), 2);
    }

    #[test]
    fn body_cues_picks_two_distinct_zones_and_rotates_recent() {
        let mut mapped = SomaticMap::new();
        mapped.insert("heart".to_string(), HashMap::from([("racing".to_string(), json!(78))]));
        mapped.insert("stomach".to_string(), HashMap::from([("nausea".to_string(), json!(75))]));
        mapped.insert("palm".to_string(), HashMap::from([("pressure".to_string(), json!(70))]));
        let recent: HashSet<String> = HashSet::from(["racing (heart)".to_string()]);
        let excluded = HashSet::new();
        let (cues, zones) = body_cues(&mapped, &recent, &excluded, &json!({}));
        assert_eq!(cues.len(), 2);
        // Same intensity bucket: the recently emitted cue rotates to the back.
        assert_eq!(cues, vec!["nausea (stomach)".to_string(), "pressure (palm)".to_string()]);
        assert!(zones.contains(&"Z3_Thoracic_Respiratory".to_string()));
        assert!(zones.contains(&"Z4_Abdominal_Visceral".to_string()));
        assert!(zones.contains(&"Z6_Peripheral_Grounding".to_string()));
    }

    #[test]
    fn body_cues_pads_resting_zones_and_hides_low_background() {
        // Only one zone present -> Z6 padded in (Z3 already there or added first).
        let mut mapped = SomaticMap::new();
        mapped.insert("heart".to_string(), HashMap::from([("beat".to_string(), json!(30))]));
        // Low-intensity global background (skin) below 20 is skipped quietly.
        mapped.insert("skin".to_string(), HashMap::from([("ache".to_string(), json!(10))]));
        let (cues, zones) = body_cues(&mapped, &HashSet::new(), &HashSet::new(), &json!({}));
        assert_eq!(cues, vec!["beat (heart)".to_string()]);
        assert_eq!(zones, vec!["Z3_Thoracic_Respiratory".to_string(), "Z6_Peripheral_Grounding".to_string()]);
    }
}
