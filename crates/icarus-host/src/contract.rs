//! Authoritative Simulacra decision contract and GBNF grammar.
//!
//! Port of `icarus/contract.py`.

use lazy_static::lazy_static;
use std::collections::{HashMap, HashSet};

/// Canonical GBNF grammar for llama.cpp constrained decoding, embedded at
/// compile time from `gbnf/golem_decision.gbnf` (identical to what
/// `render_golem_decision_gbnf()` produces in the Python source).
pub const GOLEM_DECISION_GBNF: &str = include_str!("../gbnf/golem_decision.gbnf");

lazy_static! {
    pub static ref ALLOWED_DECISION_KEYS: HashSet<&'static str> = {
        [
            "id",
            "character_id",
            "action",
            "outcome",
            "reply",
            "body_check",
            "appraisal",
            "experience",
            "activity",
            "behavior",
            "goal_events",
            "motivation_events",
            "plans",
            "learning",
            "remember",
            "dialect",
            "dream",
            "notebook",
            "need_deferral",
        ]
        .into_iter()
        .collect()
    };
    pub static ref VALID_APPRAISAL_KEYS: HashSet<&'static str> =
        ["interest", "attraction", "disgust", "unease", "uncertainty"].into_iter().collect();
    pub static ref VALID_ACTIVITY_OPS: HashSet<&'static str> =
        ["start", "complete", "extend", "interrupt", "resume"].into_iter().collect();
    pub static ref VALID_REMEMBER_KINDS: HashSet<&'static str> =
        ["detailed", "footnote", "dream"].into_iter().collect();
    pub static ref VALID_PRESSING_NEEDS: &'static [&'static str] =
        &["sleep_debt", "hunger", "fatigue"];
    pub static ref VALID_BEHAVIOR_CHOICES: HashSet<&'static str> = [
        "select", "continue", "interrupt", "refuse", "defer", "withdraw", "propose", "inactive",
    ]
    .into_iter()
    .collect();
    pub static ref VALID_GOAL_FIELDS: HashSet<&'static str> =
        ["progress", "motivation", "objective", "commitment", "status", "horizon"]
            .into_iter()
            .collect();
    pub static ref VALID_GOAL_STATUSES: HashSet<&'static str> =
        ["blocked", "abandoned", "dormant", "active", "completed"].into_iter().collect();
    pub static ref VALID_GOAL_CHOICES: HashSet<&'static str> =
        ["prevented", "passed", "pursued"].into_iter().collect();
    pub static ref VALID_MOTIVATION_FIELDS: HashSet<&'static str> =
        ["strength", "status", "reason"].into_iter().collect();
    pub static ref VALID_MOTIVATION_STATUSES: HashSet<&'static str> =
        ["dormant", "active", "abandoned"].into_iter().collect();

    /// Mirrors Simulacra scripts/golem_loop_modules/lifecycle.py BODY_STIMULUS_FIELDS.
    pub static ref BODY_STIMULUS_FIELDS: HashSet<&'static str> = [
        "food_intake",
        "exertion",
        "physical_pain",
        "pain",
        "emotional_distress",
        "cold_exposure",
        "heat_exposure",
        "noise_exposure",
        "bright_light_exposure",
        "threat_level",
        "social_pressure",
        "physical_pleasure",
        "social_comfort",
        "playful_stimulation",
        "visceral_comfort",
        "sexual_pleasure",
        "sexual_arousal",
        "tactile_contact",
        "thermal_contact",
        "musculoskeletal_soreness",
        "ocular_fatigue",
        "headache",
        "somatic_map",
        "emotions",
    ]
    .into_iter()
    .collect();

    /// Mirrors Simulacra scripts/golem_somatic.py REGION_ZONE (76 anatomical regions).
    pub static ref REGION_ZONE: HashMap<&'static str, &'static str> = {
        let mut m = HashMap::new();
        let entries: &[(&str, &str)] = &[
            ("scalp", "Z1_Cranial_Ocular"), ("head", "Z1_Cranial_Ocular"),
            ("face", "Z1_Cranial_Ocular"), ("forehead", "Z1_Cranial_Ocular"),
            ("temple", "Z1_Cranial_Ocular"), ("brow", "Z1_Cranial_Ocular"),
            ("eyelid", "Z1_Cranial_Ocular"), ("eye", "Z1_Cranial_Ocular"),
            ("ear", "Z1_Cranial_Ocular"), ("nose", "Z1_Cranial_Ocular"),
            ("cheek", "Z1_Cranial_Ocular"), ("jaw", "Z1_Cranial_Ocular"),
            ("mouth", "Z1_Cranial_Ocular"), ("lip", "Z1_Cranial_Ocular"),
            ("tongue", "Z1_Cranial_Ocular"), ("teeth", "Z1_Cranial_Ocular"),
            ("neck", "Z2_Vocal_Cervical"), ("nape", "Z2_Vocal_Cervical"),
            ("throat", "Z2_Vocal_Cervical"), ("larynx", "Z2_Vocal_Cervical"),
            ("chest", "Z3_Thoracic_Respiratory"), ("breast", "Z3_Thoracic_Respiratory"),
            ("nipple", "Z3_Thoracic_Respiratory"), ("areola", "Z3_Thoracic_Respiratory"),
            ("sternum", "Z3_Thoracic_Respiratory"), ("collarbone", "Z3_Thoracic_Respiratory"),
            ("ribs", "Z3_Thoracic_Respiratory"), ("lungs", "Z3_Thoracic_Respiratory"),
            ("heart", "Z3_Thoracic_Respiratory"), ("diaphragm", "Z3_Thoracic_Respiratory"),
            ("shoulder_blade", "Z3_Thoracic_Respiratory"), ("upper_back", "Z3_Thoracic_Respiratory"),
            ("back", "Z3_Thoracic_Respiratory"),
            ("abdomen", "Z4_Abdominal_Visceral"), ("lower_abdomen", "Z4_Abdominal_Visceral"),
            ("stomach", "Z4_Abdominal_Visceral"), ("gut", "Z4_Abdominal_Visceral"),
            ("solar_plexus", "Z4_Abdominal_Visceral"), ("flank", "Z4_Abdominal_Visceral"),
            ("lower_back", "Z4_Abdominal_Visceral"),
            ("pelvis", "Z5_Pelvic_Kinesthetic"), ("hip", "Z5_Pelvic_Kinesthetic"),
            ("groin", "Z5_Pelvic_Kinesthetic"), ("genitals", "Z5_Pelvic_Kinesthetic"),
            ("pelvic_floor", "Z5_Pelvic_Kinesthetic"), ("perineum", "Z5_Pelvic_Kinesthetic"),
            ("clitoris", "Z5_Pelvic_Kinesthetic"), ("labia", "Z5_Pelvic_Kinesthetic"),
            ("vagina", "Z5_Pelvic_Kinesthetic"), ("penis", "Z5_Pelvic_Kinesthetic"),
            ("scrotum", "Z5_Pelvic_Kinesthetic"), ("bladder", "Z5_Pelvic_Kinesthetic"),
            ("buttock", "Z5_Pelvic_Kinesthetic"), ("tailbone", "Z5_Pelvic_Kinesthetic"),
            ("shoulder", "Z6_Peripheral_Grounding"), ("upper_arm", "Z6_Peripheral_Grounding"),
            ("elbow", "Z6_Peripheral_Grounding"), ("forearm", "Z6_Peripheral_Grounding"),
            ("wrist", "Z6_Peripheral_Grounding"), ("hand", "Z6_Peripheral_Grounding"),
            ("palm", "Z6_Peripheral_Grounding"), ("knuckle", "Z6_Peripheral_Grounding"),
            ("fingertip", "Z6_Peripheral_Grounding"), ("finger", "Z6_Peripheral_Grounding"),
            ("thumb", "Z6_Peripheral_Grounding"), ("thigh", "Z6_Peripheral_Grounding"),
            ("inner_thigh", "Z6_Peripheral_Grounding"), ("knee", "Z6_Peripheral_Grounding"),
            ("shin", "Z6_Peripheral_Grounding"), ("calf", "Z6_Peripheral_Grounding"),
            ("ankle", "Z6_Peripheral_Grounding"), ("foot", "Z6_Peripheral_Grounding"),
            ("arch", "Z6_Peripheral_Grounding"), ("heel", "Z6_Peripheral_Grounding"),
            ("sole", "Z6_Peripheral_Grounding"), ("toe", "Z6_Peripheral_Grounding"),
        ];
        for (k, v) in entries {
            m.insert(*k, *v);
        }
        m
    };

    pub static ref UNPREFIXED_ONLY_LOCATIONS: HashSet<&'static str> =
        ["skin", "whole_body"].into_iter().collect();

    /// Mirrors Simulacra scripts/golem_loop_modules/lifecycle.py SYSTEM_TERMS.
    pub static ref SYSTEM_TERMS: &'static [&'static str] = &[
        "polyvagal",
        "ventral_grounded",
        "sympathetic_mobilized",
        "dorsal_freeze",
        "dissociated_tunnel",
        "defensive_active",
        "generative_active",
        "bypassed_reactive",
        "arbitrated",
        "mask_fracture",
        "mask_strain",
        "cognitive_regime",
        "constrained_deliberative",
        "pressure_band",
        "autonomic_surge",
        "internal_friction",
        "salience",
        "somatic_map",
        "priority_arbitration",
        "subconscious_visceral_truth",
        "conscious_rationalization",
        "sensory_tunneling",
        "defense_posture",
        "relational_momentum",
        "psychosomatic",
    ];

    /// Mirrors Simulacra scripts/golem_voice.py GOLEM_TELEMETRY_BLEED (including the 7 regulatory hormones).
    pub static ref TELEMETRY_BLEED_TERMS: &'static [&'static str] = &[
        "adrenaline",
        "arousal level",
        "autonomic",
        "cognitive regime",
        "constrained deliberative",
        "constrained_deliberative",
        "cortisol",
        "dopamine",
        "endocrine",
        "endorphins",
        "energy expenditure",
        "melatonin",
        "musculoskeletal",
        "ocular fatigue",
        "ocular strain",
        "oxytocin",
        "peripheral perfusion",
        "playful stimulation",
        "polyvagal",
        "postural bracing",
        "pressure band",
        "pressure_band",
        "priority arbitration",
        "psychosomatic",
        "register shift",
        "salience score",
        "serotonin",
        "sleep debt",
        "social comfort",
        "somatic",
        "vasopressin",
        "visceral comfort",
    ];
}

/// Returns true if `location` is a valid Simulacra somatic_map key.
pub fn is_valid_somatic_location(location: &str) -> bool {
    if location.is_empty() {
        return false;
    }
    if UNPREFIXED_ONLY_LOCATIONS.contains(location) {
        return true;
    }
    if REGION_ZONE.contains_key(location) {
        return true;
    }
    if let Some(base) = location.strip_prefix("left_") {
        return REGION_ZONE.contains_key(base);
    }
    if let Some(base) = location.strip_prefix("right_") {
        return REGION_ZONE.contains_key(base);
    }
    false
}

/// Renders the canonical GBNF grammar for llama.cpp constrained Simulacra
/// decisions. The grammar is embedded verbatim via `include_str!`.
pub fn render_golem_decision_gbnf() -> &'static str {
    GOLEM_DECISION_GBNF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_zone_has_76_regions() {
        assert_eq!(REGION_ZONE.len(), 76);
    }

    #[test]
    fn valid_somatic_locations() {
        assert!(is_valid_somatic_location("skin"));
        assert!(is_valid_somatic_location("whole_body"));
        assert!(is_valid_somatic_location("heart"));
        assert!(is_valid_somatic_location("left_hand"));
        assert!(is_valid_somatic_location("right_foot"));
        assert!(!is_valid_somatic_location(""));
        assert!(!is_valid_somatic_location("left_"));
        assert!(!is_valid_somatic_location("left_brain")); // brain is not a region
        assert!(is_valid_somatic_location("toe"));
    }

    #[test]
    fn gbnf_is_embedded_and_canonical() {
        let g = render_golem_decision_gbnf();
        assert!(g.contains("root           ::= think? ws decision-obj ws"));
        assert!(g.contains("\"[THINK]\" think-char* \"[/THINK]\""));
        assert!(g.contains("decision-pair"));
        assert!(g.contains("behavior-choice"));
        assert_eq!(g, GOLEM_DECISION_GBNF);
    }

    #[test]
    fn contract_sets_are_non_empty() {
        assert!(ALLOWED_DECISION_KEYS.contains("id"));
        assert!(ALLOWED_DECISION_KEYS.contains("body_check"));
        assert_eq!(VALID_PRESSING_NEEDS.len(), 3);
        assert!(VALID_BEHAVIOR_CHOICES.contains("inactive"));
        assert!(VALID_GOAL_STATUSES.contains("blocked"));
        assert!(VALID_MOTIVATION_STATUSES.contains("dormant"));
        assert!(BODY_STIMULUS_FIELDS.contains("food_intake"));
        assert!(SYSTEM_TERMS.contains(&"polyvagal"));
        assert!(TELEMETRY_BLEED_TERMS.contains(&"cortisol"));
    }
}
