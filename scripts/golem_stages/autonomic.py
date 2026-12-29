"""Computes the autonomic and polyvagal core: realm hits, loads,
activation, stress, cortisol dynamics, and the dual-circuit regime.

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


from golem_physiology import ACTIVATION_RECOVERY_MINUTES, HORMONE_RESTING_LEVELS, advance_hormone, clamp
from relationship_memory import safety_of




def stage_autonomic(t):
    # 1. Autonomic & Polyvagal calculation (CognitivePipeline §4.1)
    t.latent_hit_bonus = 0
    for rk, weight in t.state["latent_weights"].items():
        clean_rk = str(rk).replace("Realm_", "")
        if clean_rk in t.realm_hits:
            t.latent_hit_bonus += int(t.realm_hits[clean_rk] * (weight / 100.0))
            t.rules.append(f"LATENT_REALM_HIT:{clean_rk}")

    # Endorphins dull physical load: above the resting level of 15 they add
    # to the effective pain tolerance, so the same injury weighs less.
    effective_pain_tolerance = clamp(t.physical_pain_tolerance + 0.5 * (t.endorphins - 15))
    # Somatic discomfort enters stress only as physical load, weighted by the
    # same pain tolerance; it is never routed through emotional distress.
    t.physical_load = ((t.physical_pain_level + t.musculoskeletal_soreness_level
                        + t.ocular_fatigue_level + t.headache_level)
                       * (150 - effective_pain_tolerance) / 100)
    t.emotional_load = t.emotional_distress_level * (150 - t.emotional_distress_tolerance) / 100
    t.distress_load = t.physical_load + t.emotional_load
    t.appraisal_activation = 0.25 * t.interest + 0.25 * t.disgust + 0.20 * t.unease
    t.resting_activation = {"sleeping": 5, "resting": 15, "awake": 25}[t.activity]
    t.social_load = max(t.felt.get("vulnerability", 0), t.felt.get("protectiveness", 0))
    # A recorded bond with the present speaker settles the body directly:
    # felt safety feeds the calming hormones and eases stress. An unrecorded
    # or all-zero bond contributes nothing.
    t.bond_safety = clamp(safety_of(t.bond))
    t.phasic_load = (0.4 * t.threat + 0.3 * t.social_p + 0.25 * t.latent_hit_bonus
                   + 0.35 * t.exertion + t.exposure_load + 0.5 * t.distress_load
                   + t.appraisal_activation + 0.2 * t.social_load)
    # Regulatory hormones relax toward targets driven by the same loads that
    # feed activation and stress. Resting targets are the neutral points, so
    # an unstimulated tick leaves every gate at its authored threshold.
    adrenaline_target = clamp(8 + t.adrenergic_gain * 0.7 * max(0.0, t.phasic_load - 20))
    t.adrenaline = advance_hormone(t, "adrenaline", adrenaline_target, "adrenaline_decay_half_life_minutes",
                                  rise_key="adrenaline_rise_half_life_minutes")
    if t.clock_state:
        previous_target = t.history.get("hormone_targets", {}).get(
            "adrenaline", HORMONE_RESTING_LEVELS["adrenaline"])
        # An acute increase in load starts a response now, even during a
        # same-timestamp appraisal. Sustained load follows the rise curve.
        t.adrenaline = min(100.0, t.adrenaline + 0.5 * max(0, adrenaline_target - previous_target))
    touch = t.sensory_perception.get("touch", {})
    sustained_comfort = t.touch_comfort if t.sensory_history.get("touch", {}).get("sustained") else 0
    comfort = max(t.social_comfort, sustained_comfort)
    t.oxytocin = advance_hormone(t, "oxytocin",
                                clamp(15 + 0.7 * comfort + 0.2 * max(0.0, t.interest - 40) + 0.3 * t.bond_safety),
                                "oxytocin_half_life_minutes")
    if touch.get("new_contact"):
        pulse = 0.5 * max(0.0, t.touch_comfort - t.social_comfort)
        t.oxytocin = min(100.0, t.oxytocin + pulse)
    t.serotonin = advance_hormone(t, "serotonin",
                               clamp(50 + 0.3 * t.social_comfort + 0.2 * t.bond_safety
                                     - 0.4 * max(0.0, t.distress_load - 30)
                                     - 0.3 * max(0.0, t.threat - 40)),
                               "serotonin_half_life_minutes")
    t.vasopressin = advance_hormone(t, "vasopressin",
                                 clamp(0.45 * t.threat + 0.3 * t.latent_hit_bonus),
                                 "vasopressin_half_life_minutes")
    t.activation_target = clamp(t.resting_activation + t.adrenergic_gain * t.phasic_load)
    t.prior_activation = t.history.get("arousal", t.activation_target)
    t.activation = t.activation_target + max(0, t.prior_activation - t.activation_target) * 2 ** (
        -t.elapsed_minutes / (ACTIVATION_RECOVERY_MINUTES * t.recovery_scale)
    )
    t.activation = max(t.activation, 70 * t.peak_pulse)
    t.arousal = clamp(t.activation)
    t.baseline_stress = (
        10 + int(0.55 * t.threat) + int(0.2 * t.social_p) + int(0.35 * t.latent_hit_bonus)
        - int(0.15 * t.state["flexibility"])
    )
    t.exhaustion_load = max(0, t.fatigue_load - 40) * 0.2 + 0.2 * t.melatonin
    t.appraisal_stress = 0.40 * t.disgust + 0.35 * t.unease + 0.15 * t.uncertainty
    # Oxytocin calms: above its resting level of 20 it pulls stress back down.
    t.stress = clamp(
        t.baseline_stress + t.distress_load + 0.15 * t.hunger_level + t.exposure_load + t.exhaustion_load
        + t.appraisal_stress - 0.15 * max(0.0, t.oxytocin - 20) - 0.2 * t.bond_safety
    )
    if t.physical_pain == 100:
        t.activation = 100
        t.arousal = t.stress = 100
        t.rules.append("ACUTE_PHYSICAL_PAIN_OVERLOAD")
    # Integrate sustained load separately from the immediate autonomic surge.
    # Fractional history survives short ticks. Same-instant appraisals cost no time.
    # Plasma cortisol peaks tens of minutes after a stressor and clears over
    # roughly an hour, so sustained stress outlasts the immediate surge.
    t.cortisol = advance_hormone(t, "cortisol", clamp(15 + t.adrenergic_gain * 0.75 * t.stress),
                                "cortisol_decay_half_life_minutes", rise_key="cortisol_rise_half_life_minutes")
    # Adrenaline and general activation can rise during exertion or enjoyment.
    # A hormone spike amplifies an existing load before it can invoke the bypass.
    t.autonomic_surge = t.stress >= 75 or t.threat >= 80 or (t.stress >= 40 and t.adrenaline >= 70)

    t.involuntary_response = "none"
    # Serotonin shifts the stress threshold for the bypass.
    serotonin_gate = 0.1 * (t.serotonin - 50)
    if (t.stress >= 70 + serotonin_gate or t.autonomic_surge
            or (t.time_pressure == "split_second" and t.stress >= 55)):
        t.cognitive_regime = "reactive"
        t.pressure_band = "reactive"
        t.polyvagal_mode = "dorsal_freeze" if t.fatigue_load >= 75 else "sympathetic_mobilized"
        t.involuntary_response = "freeze" if t.polyvagal_mode == "dorsal_freeze" else "brace"
        t.rules.append("DUAL_CIRCUIT_REACTIVE_BYPASS")
        if t.time_pressure == "split_second" and t.stress < 70 + serotonin_gate and not t.autonomic_surge:
            t.rules.append("SPLIT_SECOND_REACTIVE_TIP")
    else:
        t.cognitive_regime = "deliberative"
        # Intermediate band: still the deliberative circuit, but constrained.
        if t.stress >= 40:
            t.pressure_band = "constrained"
            t.rules.append("PRESSURE_BAND:CONSTRAINED")
        else:
            t.pressure_band = "open"
        t.polyvagal_mode = "ventral_grounded"
        t.rules.append("DUAL_CIRCUIT_DELIBERATIVE")
