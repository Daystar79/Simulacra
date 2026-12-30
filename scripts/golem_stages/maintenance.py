"""Advances calibration-gated body maintenance: hunger, sensory
exposures, pleasure carryover, post-peak recovery state, fatigue,
sleep debt, and exhaustion.

Stage functions operate on the shared per-tick context `t` (a TickContext
created fresh by golem.run_golem each call) and follow the original
run_golem stage order exactly.
"""
from __future__ import annotations

import sys
from pathlib import Path

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import math

from golem_physiology import DEFAULT_PHYSIOLOGY_CALIBRATION, EXPOSURE_RESPONSES, PLEASURE_HALF_LIFE_MINUTES, PLEASURE_SUBCHANNELS, SOMATIC_BASELINES, THERMAL_BASELINE, THERMAL_HALF_LIFE_MINUTES, advance_hormone, canon_adult, clamp, felt_pleasure
from golem_time import parse_event_time
from golem_somatic import advance_senses
from relationship_memory import safety_of




def stage_maintenance(t):
    t.calibration = {**DEFAULT_PHYSIOLOGY_CALIBRATION, **t.state.get("physiology_calibration", {})}
    t.activity = t.stimulus.get("activity", t.history.get("activity", "awake"))
    if t.activity not in ("awake", "resting", "sleeping"):
        raise ValueError("Activity must be awake, resting, or sleeping")
    provenance = {"source": t.sensory_source}
    if "event_label" in t.stimulus:
        provenance["event_id"] = t.event_label
    if t.clock_state.get("last_event_at"):
        provenance["at"] = t.clock_state["last_event_at"]
    t.sensory_history, t.sensory_perception, t.flavor, t.sensory_memory_cues = advance_senses(
        t.stimulus.get("senses", {}), t.history.get("senses", {}), t.elapsed_ms / 1000,
        t.state.get("sensory_sensitivity", {}), provenance=provenance, asleep=t.activity == "sleeping",
    )
    t.touch_comfort = 0.0
    touch = t.sensory_perception.get("touch", {})
    if touch.get("contact") == "person":
        if touch.get("new_contact"):
            safety = safety_of(t.bond)
            quality = touch.get("quality")
            mild = quality in ("gentle", "warmth") or (quality == "pressure" and touch["intensity"] <= 35)
            gain = safety / 100 if mild and safety >= 35 and t.threat < 35 else 0.0
        else:
            gain = t.history.get("senses", {}).get("touch", {}).get("comfort_gain", 0.0)
        t.sensory_history["touch"]["comfort_gain"] = gain
        if t.threat < 35:
            t.touch_comfort = touch["intensity"] * gain
    previous_activity = t.history.get("activity", "awake")
    at = t.clock_state.get("last_event_at")
    # A timestamped event changes activity at the end of the elapsed interval.
    interval_activity = previous_activity if at else t.activity
    t.wake_clock = {key: t.history[key] for key in ("last_wake_at", "last_wake_event_id") if key in t.history}
    if at and previous_activity == "sleeping" and t.activity != "sleeping":
        t.wake_clock = {"last_wake_at": at, "last_wake_event_id": t.event_label}
    if at and "last_wake_at" in t.wake_clock:
        elapsed = parse_event_time(at) - parse_event_time(t.wake_clock["last_wake_at"])
        t.wake_clock["hours_since_wake"] = max(0.0, elapsed.total_seconds() / 3600)
    t.minutes_asleep = 0.0
    if t.activity == "sleeping" and interval_activity == "sleeping":
        t.minutes_asleep = t.history.get("minutes_asleep", 0) + t.elapsed_minutes
    t.elapsed_hours = min(t.elapsed_minutes / 60, float(t.calibration["max_elapsed_hours_per_tick"]))
    t.hunger_rate = t.calibration["hunger_sleeping_per_hour"] if interval_activity == "sleeping" else t.calibration["hunger_awake_per_hour"]
    t.accumulated_hunger = min(100.0, t.history.get("hunger", 0) + t.hunger_rate * t.elapsed_hours)
    t.food_intake = clamp(t.stimulus.get("food_intake", 0))
    t.hunger_level = max(0.0, t.accumulated_hunger - t.food_intake)
    t.hunger = clamp(t.hunger_level)

    t.exposure_history = {}
    t.exposure_state = {}
    t.exposure_feels = []
    t.exposure_load = 0.0
    for factor, (label, half_life_seconds, stress_weight, immediate_onset) in EXPOSURE_RESPONSES.items():
        exposure_key = f"{factor}_exposure"
        discomfort_key = f"{factor}_discomfort"
        exposure = clamp(t.stimulus.get(exposure_key, t.history.get(exposure_key, 0)))
        previous = t.history.get(discomfort_key, 0)
        remaining = 2 ** (-t.elapsed_ms / (1_000 * half_life_seconds))
        level = exposure + (previous - exposure) * remaining
        if immediate_onset:
            level = max(exposure, level)
        discomfort = clamp(level)
        t.exposure_history.update({exposure_key: exposure, discomfort_key: level})
        t.exposure_state.update({exposure_key: exposure, discomfort_key: discomfort})
        t.exposure_load += stress_weight * level
        if discomfort:
            t.exposure_feels.append(f"{label}: {discomfort}/100.")

    # Bidirectional thermal state: the environment pulls core temperature
    # toward its target while a contact event can add a signed delta this
    # tick (another person's warmth, feverish heat, or cold hands).
    t.thermal_delta = t.stimulus.get("thermal_contact", 0)
    if type(t.thermal_delta) is not int or not -100 <= t.thermal_delta <= 100:
        t.stimulus_warnings.append(
            f"thermal_contact ignored: must be an integer delta from -100 to 100, got {t.thermal_delta!r}")
        t.thermal_delta = 0
    t.thermal_target = clamp(THERMAL_BASELINE
                             + 0.3 * t.exposure_state["heat_discomfort"]
                             - 0.3 * t.exposure_state["cold_discomfort"])
    t.thermal_remaining = 2 ** (-t.elapsed_minutes / THERMAL_HALF_LIFE_MINUTES)
    t.previous_temperature = t.history.get("body_temperature", THERMAL_BASELINE)
    t.body_temperature_level = t.thermal_target + (
        t.previous_temperature + t.thermal_delta - t.thermal_target) * t.thermal_remaining
    t.body_temperature = clamp(t.body_temperature_level)

    t.response_time_ms = int(t.stimulus.get("response_time_ms", 2000))
    t.time_pressure = t.stimulus.get(
        "time_pressure",
        "split_second" if t.response_time_ms <= 800 else ("deliberate" if t.response_time_ms >= 2500 else "normal"),
    )

    t.profile = t.state.get("somatic_profile", SOMATIC_BASELINES)
    # Modest, bounded tuning of response gain and recovery. Appraisal supplies
    # the meaning of the event independently of the endocrine profile.
    t.adrenergic_gain = 1 + (t.profile["testosterone"] - t.profile["estradiol"]) / 500
    t.recovery_scale = 1 + (t.profile["estradiol"] - 50) / 250
    t.adult_eligible = canon_adult(t.state)
    t.remaining_pleasure = 2 ** (-t.elapsed_minutes / PLEASURE_HALF_LIFE_MINUTES)
    t.physical_pleasure = felt_pleasure(t.stimulus, t.history, "physical_pleasure", t.remaining_pleasure)
    # Tagged non-sexual comfort modalities decay on the same clock. They are
    # recorded in the body only; the adult stage never reads them.
    for channel in PLEASURE_SUBCHANNELS:
        setattr(t, channel, felt_pleasure(t.stimulus, t.history, channel, t.remaining_pleasure))
    t.tactile_contact = felt_pleasure(t.stimulus, t.history, "tactile_contact", t.remaining_pleasure)
    if "touch" in t.sensory_history or "touch" in t.stimulus.get("senses", {}):
        trace = t.sensory_history.get("touch") or {}
        sensed = t.sensory_perception.get("touch", {}).get("intensity", trace.get("level", 0))
        t.tactile_contact = max(t.tactile_contact, clamp(sensed))
    t.sexual_pleasure = (felt_pleasure(t.stimulus, t.history, "sexual_pleasure", t.remaining_pleasure)
                       if t.adult_eligible else 0)
    t.orgasm = False
    t.recovery_minutes_left = t.recovery_fraction = t.peak_pulse = 0.0
    t.recovery_duration = t.history.get("orgasm_recovery_duration", 0)
    if t.adult_eligible:
        # Apply individual calibration to the profile's simulated recovery time.
        t.recovery_minutes_left = max(0.0, t.history.get("orgasm_recovery_minutes_left", 0) - t.elapsed_minutes)
        t.threshold = t.calibration["orgasm_threshold"]
        t.orgasm = (t.recovery_minutes_left == 0 and "sexual_pleasure" in t.stimulus
                  and t.history.get("sexual_pleasure", 0) < t.threshold <= t.sexual_pleasure)
        if t.orgasm:
            t.recovery_duration = t.calibration["orgasm_recovery_minutes"] * (
                1 + (t.profile["testosterone"] - t.profile["estradiol"]) / 125
            )
            if not math.isfinite(t.recovery_duration) or t.recovery_duration <= 0:
                raise ValueError("Effective orgasm recovery interval must be finite and positive")
            t.recovery_minutes_left = t.recovery_duration
            t.rules.append("ORGASM_THRESHOLD_CROSSED")
        if t.recovery_minutes_left > 0:
            t.recovery_fraction = t.recovery_minutes_left / t.recovery_duration
            t.peak_pulse = max(0.0, 1 - (t.recovery_duration - t.recovery_minutes_left) / 0.5)
    t.exertion = clamp(t.stimulus.get("exertion", t.history.get("exertion", 0))) if t.activity == "awake" else 0
    if interval_activity == "sleeping":
        t.fatigue_rate = -float(t.calibration["fatigue_sleep_recovery_per_hour"])
        t.sleep_debt_rate = -float(t.calibration["sleep_debt_sleep_recovery_per_hour"])
    elif interval_activity == "resting":
        t.fatigue_rate = -float(t.calibration["fatigue_resting_recovery_per_hour"])
        t.sleep_debt_rate = float(t.calibration["sleep_debt_resting_per_hour"])
    else:
        interval_exertion = t.exertion if t.activity == "awake" else clamp(t.history.get("exertion", 0))
        t.fatigue_rate = float(t.calibration["fatigue_awake_per_hour"]) + float(t.calibration["fatigue_exertion_per_hour"]) * interval_exertion * t.adrenergic_gain
        t.sleep_debt_rate = float(t.calibration["sleep_debt_awake_per_hour"])

    t.previous_fatigue = t.history.get("last_fatigue", 15)
    t.previous_sleep_debt = t.history.get("sleep_debt", 0)
    t.fatigue_level = min(100.0, max(0.0, t.previous_fatigue + t.fatigue_rate * t.elapsed_hours))
    t.sleep_debt_level = min(100.0, max(0.0, t.previous_sleep_debt + t.sleep_debt_rate * t.elapsed_hours))
    if t.orgasm:
        # Post-coital somnolence scales with the intensity of the peak.
        t.fatigue_level = min(100.0, t.fatigue_level + round(
            (4 + 8 * clamp(t.sexual_pleasure) / 100) * t.adrenergic_gain))
    t.fatigue = clamp(t.fatigue_level)
    t.sleep_debt = clamp(t.sleep_debt_level)
    t.fatigue_load = max(t.fatigue_level, t.sleep_debt_level)
    # Exhaustion sets in well before collapse: a full day without sleep is
    # already exhausting, so the onset is card-tunable at a lower load.
    t.exhaustion = clamp((t.fatigue_load - t.calibration["exhaustion_onset_load"]) * 2.5)
    # Endorphins rise with bodily pleasure, exertion, and pain itself; above
    # the resting level of 15 they dull physical load in stage_autonomic.
    endorphin_target = clamp(15 + 0.35 * t.physical_pleasure + 0.25 * t.exertion
                              + 0.2 * t.physical_pain_level)
    t.endorphins = advance_hormone(t, "endorphins", endorphin_target, "endorphin_half_life_minutes")
    # Melatonin tracks sleep pressure: accumulated sleep debt plus time awake.
    wake_hours = t.wake_clock.get("hours_since_wake", 0.0)
    melatonin_target = clamp(0.75 * t.sleep_debt_level + 0.25 * clamp(wake_hours / 16 * 100))
    t.melatonin = advance_hormone(t, "melatonin", melatonin_target, "melatonin_half_life_minutes")
    t.recent_cues: list[str] = list(t.history.get("recent_cues", []))
