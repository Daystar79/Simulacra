//! Port of `golem_somatic.py`: sensory traces and body-region mapping.

use super::phys::{clamp_i, genital_response_sites, THERMAL_BASELINE};
use crate::{get_i, get_s, i, s, Json, LoopError, Result};
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

lazy_static! {
    pub static ref ZONE_MAP: HashMap<String, String> = [
        ("Z1", "Z1_Cranial_Ocular"),
        ("Z2", "Z2_Vocal_Cervical"),
        ("Z3", "Z3_Thoracic_Respiratory"),
        ("Z4", "Z4_Abdominal_Visceral"),
        ("Z5", "Z5_Pelvic_Kinesthetic"),
        ("Z6", "Z6_Peripheral_Grounding"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    /// (sense, decay_seconds, adaptation_seconds, sleep_gain, qualities)
    pub static ref SENSE_PROFILES: Vec<(&'static str, f64, f64, f64, HashSet<&'static str>)> = vec![
        ("sight", 2.0, 20.0, 0.0, HashSet::from(["light", "darkness", "contrast", "color", "motion", "pattern"])),
        ("hearing", 4.0, 30.0, 0.35, HashSet::from(["tone", "voice", "rhythm", "rumble", "sharp", "muffled"])),
        ("smell", 18.0, 25.0, 0.15, HashSet::from(["floral", "earthy", "smoky", "pungent", "sweet", "sour"])),
        ("taste", 35.0, 60.0, 0.0, HashSet::from(["sweet", "sour", "salty", "bitter", "umami"])),
        ("touch", 8.0, 45.0, 0.3, HashSet::from(["pressure", "vibration", "texture", "warmth", "cold", "movement", "gentle"])),
    ];
    pub static ref SOMATIC_ZONES: Vec<(&'static str, &'static str)> = vec![
        ("Z1_Cranial_Ocular", "scalp head face forehead temple brow eyelid eye ear nose cheek jaw mouth lip tongue teeth"),
        ("Z2_Vocal_Cervical", "neck nape throat larynx"),
        ("Z3_Thoracic_Respiratory", "chest breast nipple areola sternum collarbone ribs lungs heart diaphragm shoulder_blade upper_back back"),
        ("Z4_Abdominal_Visceral", "abdomen lower_abdomen stomach gut solar_plexus flank lower_back"),
        ("Z5_Pelvic_Kinesthetic", "pelvis hip groin genitals pelvic_floor perineum clitoris labia vagina penis scrotum bladder buttock tailbone"),
        ("Z6_Peripheral_Grounding", "shoulder upper_arm elbow forearm wrist hand palm knuckle fingertip finger thumb thigh inner_thigh knee shin calf ankle foot arch heel sole toe"),
    ];
    pub static ref REGION_ZONE: HashMap<String, String> = {
        let mut m = HashMap::new();
        for (zone, regions) in SOMATIC_ZONES.iter() {
            for region in regions.split_whitespace() {
                m.insert(region.to_string(), zone.to_string());
            }
        }
        m
    };
    static ref CUE_NAME_RE: Regex = Regex::new(r"[^\W_]+(?:[ '’\-][^\W_]+)*").unwrap();
    static ref SIDE_RE: Regex = Regex::new(r"^(left|right)_").unwrap();
}

pub fn strip_side(region: &str) -> String {
    SIDE_RE.replace(region, "").to_string()
}

pub fn sensory_sensitivity(card: &Json) -> Result<Map<String, Json>> {
    let settings = card.get("sensory_sensitivity").cloned().unwrap_or(Json::Object(Map::new()));
    let Some(obj) = settings.as_object() else {
        return Err(LoopError::invalid("sensory_sensitivity must map known senses to integer gains from 0 to 200"));
    };
    let known: HashSet<&str> = SENSE_PROFILES.iter().map(|(n, ..)| *n).collect();
    for (k, v) in obj {
        if !known.contains(k.as_str()) {
            return Err(LoopError::invalid("sensory_sensitivity must map known senses to integer gains from 0 to 200"));
        }
        match i(v) {
            Some(n) if (0..=200).contains(&n) => {}
            _ => {
                return Err(LoopError::invalid(
                    "sensory_sensitivity must map known senses to integer gains from 0 to 200",
                ))
            }
        }
    }
    Ok(obj.clone())
}

type SensorySample = (i64, Option<String>, Vec<String>);

fn sensory_sample(observation: &Json, path: &str, qualities: &HashSet<&'static str>, extra: &[&str]) -> Result<SensorySample> {
    let Some(obs) = observation.as_object() else {
        return Err(LoopError::invalid(format!("{path} requires intensity and accepts only documented observation fields")));
    };
    let allowed: HashSet<&str> = ["intensity", "quality", "cues"].into_iter().chain(extra.iter().copied()).collect();
    if obs.keys().any(|k| !allowed.contains(k.as_str())) {
        return Err(LoopError::invalid(format!("{path} requires intensity and accepts only documented observation fields")));
    }
    let intensity = match crate::get(observation, "intensity").and_then(i) {
        Some(n) if (0..=100).contains(&n) => n,
        _ => return Err(LoopError::invalid(format!("{path}.intensity must be an integer from 0 to 100"))),
    };
    let quality = match crate::get(observation, "quality") {
        None | Some(Value::Null) => None,
        Some(Value::String(q)) if qualities.contains(q.as_str()) => Some(q.clone()),
        Some(_) => {
            let mut list: Vec<&str> = qualities.iter().copied().collect();
            list.sort();
            return Err(LoopError::invalid(format!("{path}.quality must be one of {}", list.join(", "))));
        }
    };
    let cues_raw = crate::get(observation, "cues").cloned().unwrap_or(Json::Array(vec![]));
    let Some(cues_list) = cues_raw.as_array() else {
        return Err(LoopError::invalid(format!("{path}.cues accepts up to three short sensory names")));
    };
    if cues_list.len() > 3 {
        return Err(LoopError::invalid(format!("{path}.cues accepts up to three short sensory names")));
    }
    let mut cues = Vec::new();
    for cue in cues_list {
        let Some(c) = s(cue) else {
            return Err(LoopError::invalid(format!("{path}.cues accepts up to three short sensory names")));
        };
        let trimmed = c.trim();
        if !(1..=48).contains(&trimmed.len()) || !CUE_NAME_RE.is_match(trimmed) {
            return Err(LoopError::invalid(format!("{path}.cues accepts up to three short sensory names")));
        }
        let normalized = trimmed.to_lowercase();
        if !cues.contains(&normalized) {
            cues.push(normalized);
        }
    }
    Ok((intensity, quality, cues))
}

/// advance_senses: advance sensory traces before applying this tick's observations.
/// Returns (traces, perceptions, flavor, fresh_cues).
#[allow(clippy::type_complexity)]
pub fn advance_senses(
    observations: &Json, previous: &Json, elapsed_seconds: f64, sensitivity: &Json, provenance: &Json, asleep: bool,
) -> Result<(Json, Json, Option<Json>, Vec<String>)> {
    let obs_obj = observations.as_object().cloned().unwrap_or_default();
    let known: HashSet<&str> = SENSE_PROFILES.iter().map(|(n, ..)| *n).collect();
    if obs_obj.keys().any(|k| !known.contains(k.as_str())) {
        return Err(LoopError::invalid("senses must map sight, hearing, smell, taste, or touch to observations"));
    }
    let mut traces = Map::new();
    let mut perceptions = Map::new();
    let mut fresh_cues: Vec<String> = Vec::new();
    for (sense, decay, adaptation, sleep_gain, qualities) in SENSE_PROFILES.iter() {
        let old = previous.get(*sense).cloned().unwrap_or(Json::Object(Map::new()));
        let old_obj = old.as_object().cloned().unwrap_or_default();
        let mut contact: Map<String, Json> = Map::new();
        for k in ["region", "contact"] {
            if let Some(v) = old_obj.get(k) {
                contact.insert(k.to_string(), v.clone());
            }
        }
        let source = old_obj.get("source").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let quality = old_obj.get("quality").and_then(s).map(|q| q.to_string());
        let cues: Vec<String> = old_obj
            .get("cues")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|c| s(c).map(|x| x.to_string())).collect())
            .unwrap_or_default();
        let prior_sustained = old_obj.get("sustained").and_then(|v| v.as_bool()).unwrap_or(false);
        let floor = if prior_sustained { source * 0.25 } else { 0.0 };
        let half_life = if prior_sustained { *adaptation } else { *decay };
        let carried = floor + (old_obj.get("level").and_then(|v| v.as_f64()).unwrap_or(0.0) - floor) * 2f64.powf(-elapsed_seconds / half_life);

        let (mut level, mut new_observation, mut contact, mut source, mut quality, mut sustained, mut cues) =
            (carried, false, contact, source, quality, prior_sustained, cues);
        if let Some(observation) = obs_obj.get(*sense) {
            let mut extra: Vec<&str> = vec!["sustained"];
            if *sense == "taste" {
                extra.push("aroma");
            }
            if *sense == "touch" {
                extra.extend(["region", "contact"]);
            }
            let (intensity, new_quality, new_cues) = sensory_sample(observation, &format!("senses.{sense}"), qualities, &extra)?;
            let mut new_contact = Map::new();
            if *sense == "touch" {
                let region = get_s(observation, "region").unwrap_or("skin").to_string();
                if region != "skin" && !REGION_ZONE.contains_key(&strip_side(&region)) {
                    return Err(LoopError::invalid("senses.touch.region must name a known body region"));
                }
                let kind = get_s(observation, "contact").unwrap_or("unspecified").to_string();
                if !["person", "object", "unspecified"].contains(&kind.as_str()) {
                    return Err(LoopError::invalid("senses.touch.contact must be person, object, or unspecified"));
                }
                new_contact.insert("region".to_string(), json!(region));
                new_contact.insert("contact".to_string(), json!(kind));
            }
            let continuous = match crate::get(observation, "sustained") {
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| LoopError::invalid(format!("senses.{sense}.sustained must be a boolean")))?,
                None => false,
            };
            let same_contact = intensity as f64 == source && new_quality == quality && new_contact == contact;
            if !(prior_sustained && continuous && same_contact) {
                level = intensity as f64;
            }
            new_observation = !(prior_sustained && continuous && same_contact && new_cues == cues);
            if *sense == "touch" && same_contact && new_cues == cues {
                if let Some(event_id) = get_s(provenance, "event_id") {
                    if let Some(prior) = old_obj.get("provenance") {
                        if get_s(prior, "event_id") == Some(event_id) && get_s(prior, "at") == get_s(provenance, "at") {
                            new_observation = false;
                        }
                    }
                }
            }
            contact = new_contact;
            source = intensity as f64;
            quality = new_quality;
            sustained = continuous;
            cues = new_cues;
        }
        if level < 0.5 {
            continue;
        }
        let origin = if new_observation { Some(provenance.clone()) } else { old_obj.get("provenance").cloned() };
        let mut trace = Map::new();
        trace.insert("source".to_string(), json!(source));
        trace.insert("level".to_string(), json!(level));
        if let Some(q) = &quality {
            trace.insert("quality".to_string(), json!(q));
        }
        trace.insert("sustained".to_string(), json!(sustained));
        for (k, v) in &contact {
            trace.insert(k.clone(), v.clone());
        }
        if !cues.is_empty() {
            trace.insert("cues".to_string(), json!(cues));
        }
        if let Some(o) = &origin {
            trace.insert("provenance".to_string(), o.clone());
        }
        traces.insert(sense.to_string(), Json::Object(trace));
        let gain = sensitivity.get(*sense).and_then(|v| v.as_f64()).unwrap_or(100.0) / 100.0 * if asleep { *sleep_gain } else { 1.0 };
        let intensity_clamped = clamp_i(level * gain);
        if intensity_clamped >= 5 {
            let mut perception = Map::new();
            perception.insert("intensity".to_string(), json!(intensity_clamped));
            for (k, v) in &contact {
                perception.insert(k.clone(), v.clone());
            }
            if let Some(q) = &quality {
                perception.insert("quality".to_string(), json!(q));
            }
            if !cues.is_empty() {
                perception.insert("cues".to_string(), json!(cues));
            }
            if let Some(o) = &origin {
                perception.insert("provenance".to_string(), o.clone());
            }
            if *sense == "touch" && new_observation {
                perception.insert("new_contact".to_string(), json!(true));
            }
            if new_observation {
                fresh_cues.extend(cues.iter().cloned());
            }
            perceptions.insert(sense.to_string(), Json::Object(perception));
        }
    }

    // Aroma: a new mouth sample supersedes the previous aroma; ambient smells
    // run on their own trace and are never mixed into a food sample.
    let (_, odor_decay, _, _, odor_qualities) = SENSE_PROFILES.iter().find(|(n, ..)| *n == "smell").unwrap();
    let (aroma_level, aroma_quality, aroma_cues, aroma_origin) = if let Some(taste_obs) = obs_obj.get("taste") {
        let aroma = crate::get(taste_obs, "aroma").cloned().unwrap_or(json!({"intensity": 0}));
        let (level, quality, cues) = sensory_sample(&aroma, "senses.taste.aroma", odor_qualities, &[])?;
        (level as f64, quality, cues, Some(provenance.clone()))
    } else {
        let aroma = previous.get("food_aroma").cloned().unwrap_or(Json::Object(Map::new()));
        let level = aroma.get("level").and_then(|v| v.as_f64()).unwrap_or(0.0) * 2f64.powf(-elapsed_seconds / odor_decay);
        let quality = aroma.get("quality").and_then(s).map(|q| q.to_string());
        let cues = aroma
            .get("cues")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|c| s(c).map(|x| x.to_string())).collect())
            .unwrap_or_default();
        (level, quality, cues, aroma.get("provenance").cloned())
    };
    let mut flavor: Option<Json> = None;
    if aroma_level >= 0.5 {
        let mut trace = Map::new();
        trace.insert("level".to_string(), json!(aroma_level));
        if let Some(q) = &aroma_quality {
            trace.insert("quality".to_string(), json!(q));
        }
        if !aroma_cues.is_empty() {
            trace.insert("cues".to_string(), json!(aroma_cues));
        }
        if let Some(o) = &aroma_origin {
            trace.insert("provenance".to_string(), o.clone());
        }
        traces.insert("food_aroma".to_string(), Json::Object(trace));
        if !asleep {
            let sensed_aroma = clamp_i(aroma_level * sensitivity.get("smell").and_then(|v| v.as_f64()).unwrap_or(100.0) / 100.0);
            let taste_perc = perceptions.get("taste").cloned().unwrap_or(Json::Object(Map::new()));
            let taste_intensity = taste_perc.get("intensity").and_then(|v| v.as_i64()).unwrap_or(0);
            let strength = clamp_i(0.45 * taste_intensity as f64 + 0.55 * sensed_aroma as f64);
            if strength >= 5 {
                let mut f = Map::new();
                f.insert("intensity".to_string(), json!(strength));
                f.insert("taste_intensity".to_string(), json!(taste_intensity));
                f.insert("aroma_intensity".to_string(), json!(sensed_aroma));
                let mut origins = Map::new();
                if let Some(p) = taste_perc.get("provenance") {
                    origins.insert("taste".to_string(), p.clone());
                }
                if sensed_aroma >= 5 {
                    if let Some(o) = &aroma_origin {
                        origins.insert("aroma".to_string(), o.clone());
                    }
                }
                if !origins.is_empty() {
                    f.insert("provenance".to_string(), Json::Object(origins));
                }
                if let Some(q) = taste_perc.get("quality") {
                    f.insert("taste_quality".to_string(), q.clone());
                }
                if sensed_aroma >= 5 {
                    if let Some(q) = &aroma_quality {
                        f.insert("aroma_quality".to_string(), json!(q));
                    }
                    if !aroma_cues.is_empty() {
                        f.insert("aroma_cues".to_string(), json!(aroma_cues));
                        if obs_obj.contains_key("taste") {
                            fresh_cues.extend(aroma_cues.iter().cloned());
                        }
                    }
                }
                flavor = Some(Json::Object(f));
            }
        }
    }
    let mut seen = HashSet::new();
    fresh_cues.retain(|c| seen.insert(c.clone()));
    Ok((Json::Object(traces), Json::Object(perceptions), flavor, fresh_cues))
}

pub fn parse_realm_num(focus_str: &str) -> String {
    lazy_static! {
        static ref RE: Regex = Regex::new(r"\b(I|II|III|IV|V|VI|VII|VIII|IX|X)\b").unwrap();
    }
    RE.captures(focus_str)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "X".to_string())
}

/// Localized arousal sensations.
pub fn arousal_sensations(arousal: f64, sexual_arousal: i64, sites: &[String]) -> Vec<(String, String, i64)> {
    let mut out = vec![
        ("heart".to_string(), "noticeable heartbeat".to_string(), clamp_i(0.8 * (arousal - 45.0))),
        ("diaphragm".to_string(), "quicker breathing".to_string(), clamp_i(0.55 * (arousal - 50.0))),
    ];
    if sexual_arousal > 0 {
        out.push(("pelvis".to_string(), "arousal".to_string(), sexual_arousal));
        let shared = [
            ("pelvic_floor", "tension", 10.0, 0.65),
            ("perineum", "fullness", 18.0, 0.50),
            ("lower_abdomen", "warmth", 25.0, 0.55),
            ("inner_thigh", "tension", 45.0, 0.45),
            ("nipple", "sensitivity", 55.0, 0.45),
        ];
        for (region, sensation, threshold, gain) in shared {
            out.push((region.to_string(), sensation.to_string(), clamp_i((sexual_arousal as f64 - threshold) * gain)));
        }
        let sites_map = genital_response_sites();
        for region in sites {
            if let Some(entry) = sites_map.get(region).and_then(|v| v.as_array()) {
                let sensation = entry[0].as_str().unwrap_or("").to_string();
                let threshold = entry[1].as_f64().unwrap_or(0.0);
                let gain = entry[2].as_f64().unwrap_or(0.0);
                out.push((region.clone(), sensation, clamp_i((sexual_arousal as f64 - threshold) * gain)));
            }
        }
    }
    out
}

/// Map only the contacted site; a legacy scalar has no location.
pub fn tactile_sensations(touch: Option<&Json>, legacy_contact: f64, comfort: f64) -> Vec<(String, String, i64)> {
    let mut out = Vec::new();
    if let Some(Value::Object(t)) = touch {
        let region = get_s(&Json::Object(t.clone()), "region").unwrap_or("skin").to_string();
        let quality = get_s(&Json::Object(t.clone()), "quality").unwrap_or("contact").to_string();
        let intensity = get_i(&Json::Object(t.clone()), "intensity").unwrap_or(0);
        out.push((region.clone(), quality.clone(), intensity));
        if comfort > 0.0 && quality != "warmth" {
            out.push((region.clone(), "warmth".to_string(), clamp_i(0.5 * comfort)));
        }
        if comfort > 0.0 {
            out.push((region, "easing tension".to_string(), clamp_i(0.35 * comfort)));
        }
    } else if legacy_contact > 0.0 {
        out.push(("skin".to_string(), "contact".to_string(), clamp_i(legacy_contact)));
    }
    out
}

/// Diffuse surface layer: skin registers core warmth or chill.
pub fn thermal_sensations(body_temperature: f64) -> Vec<(String, String, i64)> {
    let delta = body_temperature - THERMAL_BASELINE;
    if delta >= 10.0 {
        vec![("skin".to_string(), "warmth".to_string(), clamp_i(delta))]
    } else if delta <= -10.0 {
        vec![("skin".to_string(), "chill".to_string(), clamp_i(-delta))]
    } else {
        vec![]
    }
}

/// Merge inferred and scene-local sensations; malformed observations are
/// dropped with a recorded warning instead of failing the whole tick.
pub fn somatic_map(
    stimulus: &Json, body_signals: Vec<(String, String, i64)>, mut warnings: Option<&mut Vec<String>>,
) -> Result<Json> {
    let mut regions: HashMap<String, Map<String, Json>> = HashMap::new();
    for (region, sensation, intensity) in body_signals {
        if intensity > 0 {
            regions.entry(region).or_default().insert(sensation, json!(intensity));
        }
    }
    let observations = stimulus.get("somatic_map").cloned().unwrap_or(Json::Object(Map::new()));
    let obs_obj = match observations.as_object() {
        Some(o) => o.clone(),
        None => {
            if let Some(w) = warnings.as_deref_mut() {
                w.push("somatic_map ignored: must map body regions to sensations".to_string());
                Map::new()
            } else {
                return Err(LoopError::invalid("somatic_map must map body regions to sensations"));
            }
        }
    };
    for (location, sensations) in &obs_obj {
        let region = strip_side(location);
        if !REGION_ZONE.contains_key(&region) && location != "skin" && location != "whole_body" {
            if let Some(w) = warnings.as_deref_mut() {
                w.push(format!("Unknown somatic region ignored: {location}"));
                continue;
            }
            return Err(LoopError::invalid(format!("Unknown somatic region: {location}")));
        }
        let Some(sens_map) = sensations.as_object() else {
            if let Some(w) = warnings.as_deref_mut() {
                w.push(format!("somatic_map.{location} ignored: must map sensation names to intensities"));
                continue;
            }
            return Err(LoopError::invalid("Each somatic region must map sensation names to intensities"));
        };
        for (name, value) in sens_map {
            let valid = name.trim() == name.as_str()
                && !name.trim().is_empty()
                && matches!(i(value), Some(n) if (0..=100).contains(&n));
            if !valid {
                if let Some(w) = warnings.as_deref_mut() {
                    w.push(format!(
                        "somatic_map.{location}.{name} ignored: needs a name and integer intensity from 0 to 100"
                    ));
                    continue;
                }
                return Err(LoopError::invalid("A sensation requires a name and integer intensity from 0 to 100"));
            }
            let n = i(value).unwrap();
            let entry = regions.entry(location.clone()).or_default();
            if n > 0 {
                entry.insert(name.clone(), json!(n));
            } else {
                entry.remove(name);
            }
        }
    }
    Ok(Json::Object(
        regions
            .into_iter()
            .filter(|(_, m)| !m.is_empty())
            .map(|(k, m)| (k, Json::Object(m)))
            .collect(),
    ))
}

/// Choose salient sensations across distinct zones, retaining laterality.
pub fn body_cues(mapped_body: &Json, recent: &[String], excluded: &[String], observations: &Json) -> (Vec<String>, Vec<String>) {
    let obs_obj = observations.as_object().cloned().unwrap_or_default();
    let mut candidates: Vec<(i64, String, Option<String>, String)> = Vec::new();
    if let Some(body) = mapped_body.as_object() {
        for (region, sensations) in body {
            let zone = REGION_ZONE.get(&strip_side(region)).cloned();
            let sens_map = sensations.as_object().cloned().unwrap_or_default();
            for (sensation, intensity) in &sens_map {
                let Some(intensity) = intensity.as_i64() else { continue };
                let observed = obs_obj
                    .get(region)
                    .and_then(|o| o.as_object())
                    .map(|o| o.contains_key(sensation))
                    .unwrap_or(false);
                if zone.is_none() && intensity < 20 && !observed {
                    continue;
                }
                let site = region.replace('_', " ");
                let cue = format!("{sensation} ({site})");
                candidates.push((intensity, cue, zone.clone(), sensation.clone()));
            }
        }
    }
    candidates.sort_by(|a, b| {
        let a_key = (-(a.0 / 10), recent.contains(&a.1), -a.0, a.1.clone());
        let b_key = (-(b.0 / 10), recent.contains(&b.1), -b.0, b.1.clone());
        a_key.cmp(&b_key)
    });
    let mut cues: Vec<String> = Vec::new();
    let mut zones: Vec<String> = Vec::new();
    let mut selected_sites: HashSet<Option<String>> = HashSet::new();
    for (_, cue, zone, sensation) in &candidates {
        if let Some(z) = zone {
            if !zones.contains(z) {
                zones.push(z.clone());
            }
        }
        if cues.len() < 2 && !selected_sites.contains(zone) && !excluded.contains(cue) && !excluded.contains(sensation) {
            cues.push(cue.clone());
            selected_sites.insert(zone.clone());
        }
    }
    for zone_key in ["Z3", "Z6"] {
        let zone = ZONE_MAP.get(zone_key).cloned().unwrap_or_default();
        if zones.len() < 2 && !zones.contains(&zone) {
            zones.push(zone);
        }
    }
    (cues, zones)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_realm_num_extracts_roman() {
        assert_eq!(parse_realm_num("Realm III — Grief"), "III");
        assert_eq!(parse_realm_num("no numeral"), "X");
    }

    #[test]
    fn somatic_map_merges_and_warns() {
        let stimulus = json!({"somatic_map": {"jaw": {"tension": 40}, "bogus_region": {"x": 5}}});
        let mut warnings = Vec::new();
        let mapped = somatic_map(&stimulus, vec![("stomach".to_string(), "hunger".to_string(), 30)], Some(&mut warnings)).unwrap();
        assert_eq!(mapped["jaw"]["tension"], json!(40));
        assert_eq!(mapped["stomach"]["hunger"], json!(30));
        assert_eq!(warnings.len(), 1);
        assert!(somatic_map(&json!({"somatic_map": 5}), vec![], None).is_err());
    }

    #[test]
    fn body_cues_picks_two_zones() {
        let mapped = json!({
            "jaw": {"tension": 60},
            "stomach": {"hunger": 70},
            "whole_body": {"fatigue": 10},
        });
        let (cues, zones) = body_cues(&mapped, &[], &[], &json!({}));
        assert_eq!(cues.len(), 2);
        assert!(zones.len() >= 2);
    }

    #[test]
    fn advance_senses_basic_observation() {
        let (traces, perceptions, _flavor, cues) =
            advance_senses(&json!({"sight": {"intensity": 80, "quality": "motion", "cues": ["bird"]}}), &json!({}), 0.0, &json!({}), &json!({}), false)
                .unwrap();
        assert_eq!(traces["sight"]["level"], json!(80.0));
        assert_eq!(perceptions["sight"]["intensity"], json!(80));
        assert_eq!(cues, vec!["bird".to_string()]);
        assert!(advance_senses(&json!({"sight": {"intensity": 80, "quality": "bogus"}}), &json!({}), 0.0, &json!({}), &json!({}), false).is_err());
    }

    #[test]
    fn thermal_and_tactile_sensations() {
        assert_eq!(thermal_sensations(65.0)[0].1, "warmth");
        assert_eq!(thermal_sensations(30.0)[0].1, "chill");
        assert!(thermal_sensations(50.0).is_empty());
        let touch = json!({"intensity": 60, "region": "hand", "quality": "pressure"});
        let out = tactile_sensations(Some(&touch), 0.0, 40.0);
        assert_eq!(out[0], ("hand".to_string(), "pressure".to_string(), 60));
        assert!(out.iter().any(|s| s.1 == "warmth"));
    }
}
