//! Core Golem tick (port of `golem.py` and its leaf-math modules).
//!
//! - [`phys`]: deterministic physiology scales, calibration, constants.
//! - [`somatic`]: sensory traces and body-region mapping.
//! - [`cards`]: character card hydration and durable overlay.
//! - [`run`]: `run_golem` / `finalize_tick` orchestration over [`crate::stages`].
//!
//! The authoritative homes for the physiology and card layers are the
//! `simulacra-physiology` / `simulacra-core` crates; the functions here are
//! the loop-local copies the pipeline stages call.

pub mod cards;
pub mod phys;
pub mod run;
pub mod somatic;

pub use cards::{card_defaults, load_character, overlay_durable, overlay_log, selected_card};
pub use phys::{
    canon_adult, card_age, clamp_i, combine_levels, felt_pleasure, physiology_calibration, recover_distress,
    relax_toward, somatic_profile, somatic_telemetry, sleep_excitation, APPRAISAL_HALF_LIFE_SECONDS,
    APPRAISAL_SIGNALS, HORMONE_NAMES, PLEASURE_SUBCHANNELS, THERMAL_BASELINE,
};
pub use run::{finalize_tick, run_golem, run_golem_with_psychology};
pub use somatic::{
    advance_senses, arousal_sensations, body_cues, parse_realm_num, sensory_sensitivity, somatic_map,
    tactile_sensations, thermal_sensations, REGION_ZONE, SENSE_PROFILES, SOMATIC_ZONES, ZONE_MAP,
};

// Re-export time and memory helpers the loop uses via the `golem` facade in Python.
pub use crate::{human_duration, parse_event_time, parse_event_time_str, sleep_stage, subjective_time_scale};
pub use simulacra_memory::golem_memory::{add_memory, conversation_intent, cue_keys, recall_memories};
