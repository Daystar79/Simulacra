//! Core types, somatic model, and decision-contract validation.
//!
//! Port of `Simulacra/scripts/golem_somatic.py` ([`somatic`]) and the
//! resolve-time decision validation in
//! `Simulacra/scripts/golem_loop_modules/lifecycle.py` ([`decision`]).

pub mod decision;
pub mod somatic;

pub use decision::{
    misplaced_stimulus_fields, check_behavior_timer_reply, check_forbidden_tokens,
    check_reply_jargon, character_consistency_violation, validate_decision,
    validate_appraisal, validate_behavior, validate_body_check, validate_dream,
    validate_goal_events, validate_learning, validate_motivation_events,
    validate_need_deferral, validate_plans, validate_remember, body_check_cross_checks,
    is_body_stimulus_field, DecisionContext, BodyCheck, BodySensation,
    ALLOWED_DECISION_KEYS, BANNED_PROSE_JARGON, BODY_STIMULUS_FIELDS,
    CONCESSION_PATTERNS, EMOTION_ASSERTION_PATTERNS, FORBIDDEN_CONTROL_TOKENS,
    OPPOSING_EMOTIONS, PRESSING_NEED_BANDS, REACTIVE_STRESS, SYSTEM_TERMS,
    VALID_ACTIVITY_OPS, VALID_APPRAISAL_KEYS, VALID_BEHAVIOR_CHOICES,
    VALID_GOAL_CHOICES, VALID_GOAL_FIELDS, VALID_GOAL_STATUSES,
    VALID_MOTIVATION_FIELDS, VALID_MOTIVATION_STATUSES, VALID_PLAN_KINDS,
    VALID_PRESSING_NEEDS, VALID_REMEMBER_KINDS, VALID_REQUEST_CHOICES,
};
pub use somatic::{
    advance_senses, arousal_sensations, body_cues, parse_realm_num, region_zone,
    sensory_sample, sensory_sensitivity, somatic_map, somatic_map_lenient,
    strip_laterality, tactile_sensations, thermal_sensations, sense_profile,
    AdvancedSenses, BodySignal, SenseProfile, SomaticMap, REGION_ZONE, SENSE_PROFILES,
    SOMATIC_ZONES, ZONE_MAP,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_exports_are_reachable() {
        // Somatic data.
        assert_eq!(ZONE_MAP.len(), 6);
        assert_eq!(SENSE_PROFILES.len(), 5);
        assert_eq!(SOMATIC_ZONES.len(), 6);
        assert_eq!(REGION_ZONE.len(), 76);
        // Decision contract.
        assert_eq!(BODY_STIMULUS_FIELDS.len(), 25);
        assert!(BODY_STIMULUS_FIELDS.contains(&"senses"));
        assert_eq!(ALLOWED_DECISION_KEYS.len(), 19);
        assert_eq!(SYSTEM_TERMS.len(), 25);
        assert_eq!(FORBIDDEN_CONTROL_TOKENS.len(), 8);
        assert!(!BANNED_PROSE_JARGON.is_empty());
    }
}
