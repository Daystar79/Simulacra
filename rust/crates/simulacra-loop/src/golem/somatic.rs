//! Adapter over `simulacra_core::somatic` (port of `golem_somatic.py`).
//!
//! Track A5: the loop no longer carries a private copy of the somatic map.
//! Every item here either re-exports the crate table/function or converts the
//! loop's `serde_json::Value` shapes to the crate's typed signatures. No
//! computational logic lives in this file.

use crate::{Json, LoopError, Result};
use serde_json::Map;
use simulacra_core::somatic as cs;
use std::collections::{HashMap, HashSet};

pub use simulacra_core::somatic::{REGION_ZONE, SENSE_PROFILES, SOMATIC_ZONES, ZONE_MAP};

/// Whole-range round-half-to-even to the crate's integer scales.
fn as_i64(x: f64) -> i64 {
    simulacra_physiology::clamp(x, i64::MIN, i64::MAX)
}

pub fn strip_side(region: &str) -> String {
    cs::strip_laterality(region).to_string()
}

pub fn sensory_sensitivity(card: &Json) -> Result<Map<String, Json>> {
    let m = cs::sensory_sensitivity(card).map_err(LoopError::invalid)?;
    Ok(m.into_iter().map(|(k, v)| (k, serde_json::json!(v))).collect())
}

/// advance_senses: advance sensory traces before applying this tick's observations.
/// Returns (traces, perceptions, flavor, fresh_cues).
#[allow(clippy::type_complexity)]
pub fn advance_senses(
    observations: &Json, previous: &Json, elapsed_seconds: f64, sensitivity: &Json, provenance: &Json, asleep: bool,
) -> Result<(Json, Json, Option<Json>, Vec<String>)> {
    let sens: HashMap<String, i64> = sensitivity
        .as_object()
        .map(|o| o.iter().filter_map(|(k, v)| v.as_i64().map(|n| (k.clone(), n))).collect())
        .unwrap_or_default();
    let r = cs::advance_senses(observations, previous, elapsed_seconds, &sens, provenance, asleep)
        .map_err(LoopError::invalid)?;
    Ok((Json::Object(r.traces), Json::Object(r.perceptions), r.flavor, r.fresh_cues))
}

pub fn parse_realm_num(focus_str: &str) -> String {
    cs::parse_realm_num(focus_str)
}

/// Localized arousal sensations.
pub fn arousal_sensations(arousal: f64, sexual_arousal: i64, sites: &[String]) -> Vec<(String, String, i64)> {
    cs::arousal_sensations(as_i64(arousal), sexual_arousal, sites)
}

/// Map only the contacted site; a legacy scalar has no location.
pub fn tactile_sensations(touch: Option<&Json>, legacy_contact: f64, comfort: f64) -> Vec<(String, String, i64)> {
    cs::tactile_sensations(touch, as_i64(legacy_contact), as_i64(comfort))
}

/// Diffuse surface layer: skin registers core warmth or chill.
pub fn thermal_sensations(body_temperature: f64) -> Vec<(String, String, i64)> {
    cs::thermal_sensations(body_temperature)
}

/// Merge inferred and scene-local sensations; malformed observations are
/// dropped with a recorded warning instead of failing the whole tick.
pub fn somatic_map(
    stimulus: &Json, body_signals: Vec<(String, String, i64)>, mut warnings: Option<&mut Vec<String>>,
) -> Result<Json> {
    let signals: Vec<cs::BodySignal> = body_signals;
    let map = match warnings.as_deref_mut() {
        Some(w) => cs::somatic_map_lenient(stimulus, &signals, w),
        None => cs::somatic_map(stimulus, &signals).map_err(LoopError::invalid)?,
    };
    Ok(Json::Object(
        map.into_iter()
            .map(|(k, m)| (k, Json::Object(m.into_iter().collect())))
            .collect(),
    ))
}

/// Choose salient sensations across distinct zones, retaining laterality.
pub fn body_cues(mapped_body: &Json, recent: &[String], excluded: &[String], observations: &Json) -> (Vec<String>, Vec<String>) {
    let map: cs::SomaticMap = mapped_body
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| {
                    v.as_object()
                        .map(|m| (k.clone(), m.iter().map(|(ik, iv)| (ik.clone(), iv.clone())).collect::<HashMap<_, _>>()))
                })
                .collect()
        })
        .unwrap_or_default();
    let recent_set: HashSet<String> = recent.iter().cloned().collect();
    let excluded_set: HashSet<String> = excluded.iter().cloned().collect();
    cs::body_cues(&map, &recent_set, &excluded_set, observations)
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

    #[test]
    fn sensation_intensities_round_half_to_even_like_python() {
        // 0.8 * (52.5 - 45.0) = 6.0 exactly; use a .5 boundary via clamp path:
        // thermal delta of 10.5 rounds half-to-even to 10, not 11.
        let out = thermal_sensations(60.5);
        assert_eq!(out[0].2, 10);
    }
}
