"""Builds the affective impulse, the release/pressure integration,
salient emotions, and validated willingness/urge signals.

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


from golem_physiology import APPRAISAL_HALF_LIFE_SECONDS, advance_hormone, clamp
from golem_psychology import bias_state_for, psychology_mode

DOPAMINE_ORGASM_PULSE = 35.0
DOPAMINE_MEAL_PULSE_MAX = 30.0


def stage_affect(t):
    t.emotional_intensity = clamp(25 + int(0.5 * t.stress) + int(0.3 * t.arousal))
    # Relative activation, with separate body and appraisal inputs.
    # These are simulation scales rather than measured hormone concentrations.
    t.release = {
        "alarm": max(t.physical_load, t.threat, t.unease),
        "reward": max(t.appraisal_effects["delight"], t.interest * 0.5),
        "settling": t.appraisal_effects["relief"],
    }
    t.prior_release = t.history.get("release_state", {})
    # Sustain an already appraised alarm under prolonged endocrine load.
    # This changes its recovery curve without assigning a new feeling.
    t.alarm_half_life = APPRAISAL_HALF_LIFE_SECONDS * t.recovery_scale * (1 + max(0, t.cortisol - 15) / 100)
    t.alarm_remaining = 2 ** (-t.elapsed_ms / (1000 * t.alarm_half_life))
    for key, value in t.release.items():
        decay = t.alarm_remaining if key == "alarm" else t.remaining_appraisal
        t.release[key] = min(100, max(value, t.prior_release.get(key, 0) * decay))
    # 2. Affective impulse. Release computes first so one shared decision
    # drives both the impulse here and the drives in arbitration. The body
    # still owns the reactive bypass: an involuntary response isn't a choice,
    # and no Realm gets to rename a freeze.
    t.bias_state = bias_state_for(
        t.threat, t.latent_hit_bonus, t.unease, t.stress, t.interest,
        t.release["reward"], t.release["settling"], t.attraction,
        t.active_realm_key, t.realm_hits)
    t.psychology_mode = psychology_mode(t.bias_state, t.cognitive_regime)
    if t.cognitive_regime == "reactive":
        t.primary_emotion, t.secondary_emotion = "guarded_alert", "tension"
        t.impulse = t.involuntary_response
    elif t.threat >= 35 or t.latent_hit_bonus >= 15:
        t.primary_emotion, t.secondary_emotion = "cool_amusement", "guarded_recognition"
        t.impulse = "reframe_and_deflect"
    else:
        t.primary_emotion, t.secondary_emotion = "warm_amusement", "poised_curiosity"
        t.impulse = "lean_in_and_steer"
    if t.psychology_profile and t.cognitive_regime != "reactive":
        # Dormant claims no pull. Borrowing the passage impulse for a quiet
        # turn would dress absence of pressure up as growth.
        t.impulse = ("no_realm_pull_claimed" if t.psychology_mode == "dormant"
                     else t.psychology_profile[t.psychology_mode]["impulse"])
    t.rules.append(f"PSYCHOLOGY_MODE:{t.psychology_mode}")
    t.emotional_pressures = {
        "fear": t.release["alarm"], "joy": t.release["reward"], "relief": t.release["settling"],
        "sadness": t.appraisal_effects["loss"], "anger": t.appraisal_effects["frustration"],
        "anticipation": t.appraisal_effects["anticipation"], "disgust": t.disgust,
    }
    t.emotional_pressures.update(interest=t.interest, unease=t.unease, uncertainty=t.uncertainty)
    for name, intensity in t.felt.items():
        t.emotional_pressures[name] = max(t.emotional_pressures.get(name, 0), intensity)
    t.emotions = {name: clamp(value) for name, value in t.emotional_pressures.items() if clamp(value)}
    t.salient = sorted((name for name in t.emotional_pressures if t.emotional_pressures[name] >= 40),
                     key=t.emotional_pressures.get, reverse=True)
    if t.salient:
        if t.cognitive_regime == "reactive":
            t.secondary_emotion = t.salient[0]
        else:
            t.primary_emotion = t.salient[0]
            if len(t.salient) > 1:
                t.secondary_emotion = t.salient[1]
        t.emotional_intensity = max(t.emotional_intensity, clamp(t.emotional_pressures[t.salient[0]]))

    for key in ("willingness_to_pursue", "willingness_to_be_seen"):
        if key in t.stimulus and (type(t.stimulus[key]) is not int or not 0 <= t.stimulus[key] <= 100):
            raise ValueError(f"{key} must be an integer from 0 to 100")
    # Dopamine tracks reward and interest; above its resting level of 25 it
    # lifts the willingness to pursue beyond what the scene alone supplies.
    t.dopamine = advance_hormone(t, "dopamine", clamp(25 + 0.5 * t.release["reward"] + 0.25 * t.interest),
                               "dopamine_half_life_minutes")
    # Eating supplies an immediate reward, scaled by intake and hunger relief.
    # Fresh meal enjoyment adds to it. Carried comfort does not retrigger it.
    hunger_relief = t.accumulated_hunger - t.hunger_level
    meal_pulse = 0.05 * t.food_intake + 0.15 * hunger_relief
    if t.food_intake > 0:
        meal_pulse = min(DOPAMINE_MEAL_PULSE_MAX,
                         meal_pulse + 0.3 * t.stimulus.get("visceral_comfort", 0))
    orgasm_pulse = DOPAMINE_ORGASM_PULSE if t.orgasm else 0
    t.dopamine = min(100.0, t.dopamine + meal_pulse + orgasm_pulse)
    t.pursuit = t.stimulus.get("willingness_to_pursue", max(
        t.interest, t.release["reward"], t.hunger * 0.5, 0.5 * max(0.0, t.dopamine - 25)))
    t.urge = t.stimulus.get("urge")
    if t.urge is not None:
        if (not isinstance(t.urge, dict) or not isinstance(t.urge.get("action"), str)
                or not t.urge["action"].strip() or type(t.urge.get("strength")) is not int
                or not 0 <= t.urge["strength"] <= 100):
            raise ValueError("urge requires an action and an integer strength from 0 to 100")
        if t.cognitive_regime != "reactive" and t.urge["strength"]:
            t.impulse = t.urge["action"].strip()
