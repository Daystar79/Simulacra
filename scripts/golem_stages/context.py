"""Per-tick pipeline context.

Stage functions share one TickContext. Slots make an undeclared attribute
(a typo or a leftover loop variable) fail with AttributeError at the exact
line that sets it, instead of surfacing later as a confusing read error.
"""
from __future__ import annotations

from typing import Any


class TickContext:
    __slots__ = (
        "state", "stimulus", "history",
        "rules", "stimulus_warnings",
        "threat", "social_p", "physical_pain_tolerance", "emotional_distress_tolerance",
        "realm_hits", "context", "target", "event_label", "elapsed_ms", "clock_state",
        "elapsed_minutes", "appraisal", "prior_appraisal_effects", "remaining_appraisal",
        "appraisal_effects", "felt", "updates", "interest", "attraction", "disgust",
        "unease", "uncertainty", "visceral_revulsion", "pain_baseline", "distress_baseline",
        "physical_pain_level", "emotional_distress_level", "physical_pain",
        "emotional_distress", "musculoskeletal_soreness_level", "ocular_fatigue_level",
        "headache_level", "musculoskeletal_soreness", "ocular_fatigue", "headache",
        "calibration", "activity", "wake_clock", "minutes_asleep", "elapsed_hours",
        "hunger_rate", "accumulated_hunger", "food_intake", "hunger_level", "hunger",
        "exposure_history", "exposure_state", "exposure_feels", "exposure_load",
        "sensory_source", "sensory_history", "sensory_perception", "sensory_cues", "sensory_memory_cues", "flavor",
        "touch_comfort",
        "thermal_delta", "thermal_target", "thermal_remaining", "previous_temperature",
        "body_temperature_level", "body_temperature",
        "response_time_ms", "time_pressure", "profile", "adrenergic_gain",
        "recovery_scale", "adult_eligible", "remaining_pleasure", "physical_pleasure",
        "social_comfort", "playful_stimulation", "visceral_comfort", "tactile_contact",
        "sexual_pleasure", "orgasm", "recovery_minutes_left", "recovery_fraction",
        "peak_pulse", "recovery_duration", "exertion", "fatigue_rate", "sleep_debt_rate",
        "previous_fatigue", "previous_sleep_debt", "fatigue_level", "sleep_debt_level",
        "fatigue", "sleep_debt", "fatigue_load", "exhaustion", "recent_cues",
        "latent_hit_bonus", "physical_load", "emotional_load", "distress_load",
        "appraisal_activation", "resting_activation", "social_load", "phasic_load",
        "activation_target", "prior_activation", "activation", "arousal",
        "baseline_stress", "exhaustion_load", "appraisal_stress", "stress",
        "cortisol",
        "adrenaline", "dopamine", "serotonin", "oxytocin", "vasopressin",
        "endorphins", "melatonin", "hormone_targets",
        "autonomic_surge", "involuntary_response", "cognitive_regime", "pressure_band", "polyvagal_mode",
        "active_realm_key", "tier", "pressure_tier", "commit_eligible",
        "realm_data", "realm_psychology", "psychology_profile", "psychology_mode",
        "hit_realm_key", "psychology", "expression",
        "emotional_intensity", "primary_emotion", "secondary_emotion", "impulse",
        "release", "prior_release", "alarm_half_life", "alarm_remaining",
        "emotional_pressures", "emotions", "salient", "pursuit", "urge",
        "bias_state", "defense_posture", "mask_strain", "mask_fracture", "drives",
        "intake_boost", "wound", "gift", "closed_account", "wound_slug", "defensive_drive",
        "winning_drive", "salience_score", "internal_friction", "arbitration_status",
        "drive_level", "sexual_response", "excitation", "inhibition", "sexual_arousal",
        "lingering_arousal", "baseline_drive", "previous_drive", "bodily_load",
        "target_drive", "new_attraction", "cue_excitation", "prior_excitation",
        "half_life", "recovery", "residual", "remaining", "sleep_pulse", "shock", "excitation_ceiling",
        "tactile_excitation", "positive_appraisal", "transfer_excitation", "threshold",
        "bond", "phys_attr", "emot_attr", "status_dynamic", "momentum",
        "mapped_body", "somatic_cues", "zones", "cue_text", "zone_text", "feels",
        "rationalization", "visceral_truth", "snapshot", "schema", "schema_errors",
        "guarded", "recalled", "recent_inquiries", "intent",
    )

    def __init__(self, state: dict[str, Any], stimulus: dict[str, Any], history: dict[str, Any]):
        self.state = state
        self.stimulus = stimulus
        self.history = history
        self.hormone_targets = {}
