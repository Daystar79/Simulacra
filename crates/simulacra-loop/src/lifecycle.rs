//! Event queue, body tick execution, post-decision appraisal, and turn
//! resolution (port of `golem_loop_modules/lifecycle.py`).

pub mod advance;
pub mod core;
pub mod resolve;

pub use advance::{
    advance, behavior_deadline, maintain_scheduled_sleep, next_queued_event, scheduled_sleep_maintenance,
    wake_status,
};
pub use core::{
    apply_appraisal, body_tick, character_consistency_violation, copied_card_field, enqueue,
    operator_flags, pressing_needs, recent_events, record_body_check_stats, record_need_deferrals,
    record_voice_drift_stats, render_presentation, require_consistent_reply, states_sleep_onset,
    stabilize_incomplete_stimulus, validated_body_check, ACTIVE_MEMORY_WINDOW_SECONDS,
    MEMORY_FOLLOW_UP_SECONDS, BODY_STIMULUS_FIELDS, CONCESSION_PATTERNS, OPERATOR_FLAG_AFTER_HOURS,
    PRESSING_NEED_BANDS, PRESSING_NEED_CUES, REACTIVE_STRESS, SYSTEM_TERMS,
};
pub use resolve::resolve;
