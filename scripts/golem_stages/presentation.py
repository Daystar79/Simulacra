"""Builds body signal mapping, narrative feels, visceral truth,
and the schema-validated psychosomatic snapshot.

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

from golem_physiology import THERMAL_BASELINE, clamp, somatic_telemetry

from golem_time import sleep_stage
from golem_psychology import expression_block, perceptual_warp, psychology_block, realm_profile
from golem_somatic import arousal_sensations, body_cues, somatic_map, tactile_sensations, thermal_sensations




def _label(value):
    """Card bias/gift fields may be plain text or a mapping with a name."""
    if isinstance(value, dict):
        return str(value.get("name") or value)
    return value if isinstance(value, str) else str(value)


def stage_presentation(t):
    # 7. Durable commit eligibility (CognitivePipeline §8)
    t.pressure_tier = "High" if t.stress >= 70 else ("Medium" if t.stress >= 45 else "Low")
    t.commit_eligible = t.pressure_tier in ("Medium", "High")
    t.rules.append(f"COMMIT_GATE:{'ELIGIBLE' if t.commit_eligible else 'EPHEMERAL_ONLY'}")

    # Ordinary maintenance pressure contributes to the body state before it
    # becomes salient enough to offer as a felt cue.
    hunger_cue = t.hunger if t.hunger >= 40 else 0
    fatigue_cue = t.fatigue if t.fatigue >= 40 else 0
    sleep_debt_cue = t.sleep_debt if t.sleep_debt >= 40 else 0
    t.mapped_body = somatic_map(t.stimulus, (
        ("stomach", "hunger", hunger_cue), ("gut", "queasiness", t.visceral_revulsion),
        ("eye", "light discomfort", t.exposure_state["bright_light_discomfort"]),
        ("ear", "noise discomfort", t.exposure_state["noise_discomfort"]),
        ("skin", "cold discomfort", t.exposure_state["cold_discomfort"]),
        ("skin", "heat discomfort", t.exposure_state["heat_discomfort"]),
        ("whole_body", "fatigue", fatigue_cue), ("whole_body", "pain", t.physical_pain),
        ("chest", "breathing effort", t.exertion),
        ("jaw", "tension", clamp((t.stress - 35) * 0.7)),
        ("shoulder", "bracing", clamp(t.stress - 45) if t.involuntary_response == "brace" else 0),
        ("eyelid", "heaviness", clamp(fatigue_cue - 35)),
        ("thigh", "heaviness", clamp(t.exertion - 40)),
        ("shoulder", "easing tension", clamp(t.release["settling"] - 25)),
        ("whole_body", "physical pleasure", clamp(t.physical_pleasure)),
        ("whole_body", "social comfort", clamp(t.social_comfort)),
        ("whole_body", "playful lift", clamp(t.playful_stimulation)),
        ("stomach", "warm contentment", clamp(t.visceral_comfort)),
        ("back", "soreness", t.musculoskeletal_soreness),
        ("eye", "strain", t.ocular_fatigue),
        ("head", "ache", t.headache),
        ("pelvic_floor", "involuntary contractions", clamp(85 * t.peak_pulse)),
        *thermal_sensations(t.body_temperature),
        *tactile_sensations(t.sensory_perception.get("touch"), t.tactile_contact, t.touch_comfort),
        *arousal_sensations(t.arousal, t.sexual_arousal, t.state.get("arousal_regions", ())),
    ), t.stimulus_warnings)
    t.somatic_cues, t.zones = body_cues(
        t.mapped_body, t.recent_cues, t.state.get("excluded_cues", ()), t.stimulus.get("somatic_map", {})
    )
    t.rules.append(f"SOMATIC_MAP:{t.tier}")

    t.cue_text = "; ".join(t.somatic_cues)
    t.zone_text = ", ".join(t.zones)
    t.feels = f"{t.cue_text} ({t.zone_text})." if t.cue_text else "No salient localized cue."
    t.sensory_cues = []
    for sense, perception in t.sensory_perception.items():
        names = perception.get("cues") or ([perception["quality"]] if "quality" in perception else [])
        detail = f" ({', '.join(names)})" if names else ""
        if "region" in perception:
            detail += f" at {perception['region'].replace('_', ' ')}"
        t.sensory_cues.append(f"{sense.capitalize()}{detail}: {perception['intensity']}/100")
    if t.flavor and t.flavor["aroma_intensity"] >= 5:
        aroma = ", ".join(t.flavor.get("aroma_cues", ())) or t.flavor.get("aroma_quality")
        detail = f" ({aroma} aroma)" if aroma else ""
        t.sensory_cues.append(f"Flavor{detail}: {t.flavor['intensity']}/100")
    if t.sensory_cues:
        t.feels += " " + "; ".join(t.sensory_cues) + "."
    if hunger_cue:
        t.feels += f" Hunger: {t.hunger}/100."
    if fatigue_cue:
        t.feels += f" Physical fatigue: {t.fatigue}/100."
    if sleep_debt_cue:
        t.feels += f" Sleep debt: {t.sleep_debt}/100."
    if t.exhaustion:
        t.feels += f" Exhaustion: {t.exhaustion}/100."
    if t.exposure_feels:
        t.feels += " " + " ".join(t.exposure_feels)
    if t.visceral_revulsion >= 50:
        t.feels += " The stomach turns."
    if t.body_temperature >= THERMAL_BASELINE + 20:
        t.feels += f" Flushed warmth: {t.body_temperature}/100."
    elif t.body_temperature <= THERMAL_BASELINE - 20:
        t.feels += f" Chilled: {t.body_temperature}/100."
    if t.musculoskeletal_soreness >= 40:
        t.feels += f" Sore muscles: {t.musculoskeletal_soreness}/100."
    if t.ocular_fatigue >= 40:
        t.feels += f" Tired eyes: {t.ocular_fatigue}/100."
    if t.headache >= 40:
        t.feels += f" Headache: {t.headache}/100."
    if t.sexual_arousal:
        t.feels += f" Sexual arousal: {t.sexual_arousal}/100."
    if t.involuntary_response == "freeze":
        t.feels = f"The body freezes involuntarily. {t.feels}"
    elif t.involuntary_response == "brace":
        t.feels = f"The body braces involuntarily. {t.feels}"
    t.rationalization = f"I am addressing what is in front of me through {t.state['active_focus']}."
    if t.closed_account:
        t.visceral_truth = "Account stays closed; others' hesitation is read as leverage or weakness."
        t.rationalization = "I am simply naming what is obvious and keeping the room moving."
    elif t.bias_state == "DEFENSIVE_ACTIVE":
        t.visceral_truth = f"Pressure against {t.wound or 'personal boundaries'} registers as exposure or loss of footing."
    elif t.bias_state == "GENERATIVE_ACTIVE":
        t.visceral_truth = f"Anchored in {t.gift or 'the present moment'}; attention stays clear without forcing control."
    else:
        t.visceral_truth = f"Baseline {t.state['active_focus']} awareness; {t.wound or 'the defensive response'} stays unactivated."

    # Psychology and expression, built after sensation is finished so
    # neither can reach back into the body map or the feels text.
    t.psychology = {}
    if t.psychology_profile:
        latent = None
        if t.hit_realm_key != t.active_realm_key:
            hit = realm_profile(t.realm_psychology, t.hit_realm_key)
            if hit:
                latent = {"realm": t.hit_realm_key, "realm_name": hit.get("name", ""),
                          "lens": hit.get("perceptual_lens", "")}
                # A latent hit on a dormant turn colors attention; it doesn't
                # manufacture a pull the turn itself didn't claim.
                if t.psychology_mode in hit:
                    latent["impulse_plain"] = hit[t.psychology_mode].get("impulse_plain", "")
        t.psychology = psychology_block(
            t.psychology_profile, t.active_realm_key, t.psychology_mode,
            t.bias_state, t.wound, t.gift, t.defense_posture, latent,
            wheel_note=t.realm_psychology.get("wheel_note", ""))
        if not t.closed_account:
            # Her own wound or gift stays named; the Realm adds what the
            # pressure means, which the template never knew.
            t.visceral_truth = f"{t.visceral_truth} {t.psychology['meaning']}".strip()
            # outward stays in the psychology block as a possibility. Putting
            # it in conscious_rationalization would dictate what she shows.
    excluded = set(t.state.get("excluded_cues", ()))
    if t.state.get("conversational_stance") == "dominant":
        excluded.add("scan eyes for approval")
    t.expression = expression_block(
        t.realm_data, t.hit_realm_key, t.stress, t.release["settling"], t.realm_hits,
        t.recent_cues, f"{t.state['character_id']}:{t.event_label}:{len(t.recent_cues)}", excluded)
    if t.expression["cues"]:
        t.rules.append(f"EXPRESSION:{t.hit_realm_key}:{t.expression['tier']}")

    safety = clamp(t.bond.get("emotional_safety", t.bond.get("trust", 0)))
    intimacy = 0
    if safety:
        intimacy = clamp(t.stimulus.get("willingness_to_be_seen",
                         safety - t.threat * 0.5 - t.unease * 0.25
                         - t.bond.get("resentment_friction", 0) * 0.25))

    t.snapshot = {
        "character_id": t.state["character_id"],
        "timestamp_or_movement": t.event_label,
        "autonomic_state": {
            "endocrine_state": {"estradiol": t.profile["estradiol"], "testosterone": t.profile["testosterone"],
                                "cortisol": clamp(t.cortisol),
                                "adrenaline": clamp(t.adrenaline), "dopamine": clamp(t.dopamine),
                                "serotonin": clamp(t.serotonin), "oxytocin": clamp(t.oxytocin),
                                "vasopressin": clamp(t.vasopressin), "endorphins": clamp(t.endorphins),
                                "melatonin": clamp(t.melatonin)},
            "somatic_telemetry": somatic_telemetry(
                t.profile, t.arousal, max(t.stress, t.cortisol - 15), t.cortisol, t.exertion, t.fatigue,
                max(t.sexual_arousal, t.release["reward"], t.exposure_state["heat_discomfort"]),
            ),
            "polyvagal_mode": t.polyvagal_mode,
            "cognitive_regime": t.cognitive_regime,
            "pressure_band": t.pressure_band,
            "arousal": t.arousal,
            "sexual_drive": clamp(t.drive_level),
            "sexual_excitation": clamp(t.excitation),
            "sexual_inhibition": clamp(t.inhibition),
            "sexual_arousal": t.sexual_arousal,
            "lingering_arousal": t.lingering_arousal,
            "physical_pleasure": clamp(t.physical_pleasure),
            "social_comfort": clamp(t.social_comfort),
            "playful_stimulation": clamp(t.playful_stimulation),
            "visceral_comfort": clamp(t.visceral_comfort),
            "sexual_pleasure": clamp(t.sexual_pleasure),
            "body_temperature": t.body_temperature,
            "musculoskeletal_soreness": t.musculoskeletal_soreness,
            "ocular_fatigue": t.ocular_fatigue,
            "headache": t.headache,
            "orgasm": t.orgasm,
            "orgasm_recovery": clamp(100 * t.recovery_fraction),
            "visceral_revulsion": t.visceral_revulsion,
            "stress": t.stress,
            "fatigue": t.fatigue,
            "sleep_debt": t.sleep_debt,
            "exhaustion": t.exhaustion,
            "activity": t.activity,
            **({"sleep_stage": sleep_stage(t.minutes_asleep)} if t.activity == "sleeping" else {}),
            "exertion": t.exertion,
            "hunger": t.hunger,
            **t.exposure_state,
            "physical_pain": t.physical_pain,
            "emotional_distress": t.emotional_distress,
            "physical_pain_tolerance": t.physical_pain_tolerance,
            "emotional_distress_tolerance": t.emotional_distress_tolerance,
            "primary_somatic_zones": t.zones,
            "somatic_map": t.mapped_body,
            "autonomic_surge": t.autonomic_surge,
            "involuntary_response": t.involuntary_response,
        },
        "affective_state": {
            "initiative": clamp(t.pursuit - t.exhaustion * 0.25),
            "release_state": {key: clamp(value) for key, value in t.release.items()},
            "emotions": t.emotions,
            "primary_emotion": t.primary_emotion,
            "secondary_emotion": t.secondary_emotion,
            "emotional_intensity": t.emotional_intensity,
            "impulse": t.impulse,
        },
        "subconscious_bias": {
            "active_wound": _label(t.state["cognitive_bias"]),
            "active_gift": _label(t.state["cognitive_gift"]),
            "bias_state": t.bias_state,
            "perceptual_warp": (perceptual_warp(t.psychology_profile, t.psychology_mode, t.wound, t.gift)
                                if t.psychology_profile else
                                f"Filters stimulus through {t.state['active_focus']} ({t.bias_state})."),
            "subconscious_visceral_truth": t.state.get("subconscious_visceral_truth") or t.visceral_truth,
            "conscious_rationalization": t.state.get("conscious_rationalization") or t.rationalization,
            "defense_posture": t.defense_posture,
        },
        "social_mask": {
            "facade_type": t.state["social_facade"],
            "mask_strain": t.mask_strain,
            "mask_fracture": t.mask_fracture,
            # A fracture tell is expression by definition, so the catalog
            # cue leads when one exists; sensation is the fallback.
            "fracture_tell": ("; ".join(t.expression["cues"]) or t.cue_text)
                             if t.mask_strain >= (22 if t.pressure_band == "constrained" else 30)
                             and (t.expression["cues"] or t.cue_text) else "none",
        },
        "relational_vectors": {
            t.target: {
                "intimacy": intimacy,
                "emotional_safety": safety,
                "attraction_physical": t.phys_attr,
                "attraction_emotional": t.emot_attr,
                "respect_competence": clamp(t.bond.get("respect_competence", 0)),
                "status_dynamic": t.status_dynamic,
                "resentment_friction": clamp(int(t.bond.get("resentment_friction", 0)) + int(0.3 * t.threat)),
                "relational_momentum": t.momentum,
            }
        },
        "priority_arbitration": {
            "winning_drive": t.winning_drive,
            "salience_score": t.salience_score,
            "arbitration_status": t.arbitration_status,
            "internal_friction": t.internal_friction,
            "competing_drives": t.drives,
        },
        "output_vector": {"feels": t.feels},
        **({"psychology": t.psychology} if t.psychology else {}),
        "expression": t.expression,
    }
