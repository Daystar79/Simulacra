"""Applies subconscious bias, social mask strain, and drive
priority arbitration with the time-based tiebreakers.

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

import re
from typing import Any

from golem_physiology import clamp
from golem_psychology import psychology_drives




def stage_arbitration(t):
    # 3. Subconscious Bias & Defense Posture. Affect already made this
    # decision from the same inputs, so the impulse and the drives agree.
    # The card's defense posture always wins over any Realm default.
    t.defense_posture = t.state["defense_posture"] if t.bias_state == "DEFENSIVE_ACTIVE" else "none"
    t.rules.append(f"BIAS_{t.bias_state}")

    # 4. Social Masking & Strain
    # Constrained deliberation strains the mask faster than open deliberation
    # and lowers the fracture line, so a tell is more likely before the bypass.
    strain_gain = 0.85 if t.pressure_band == "constrained" else 0.6
    t.mask_strain = clamp(int(strain_gain * t.stress) + int(0.25 * t.latent_hit_bonus) - int(0.1 * t.state["flexibility"]))
    # Serotonin steadies the mask: above its resting level of 50 the fracture
    # threshold rises; below it, the facade cracks sooner.
    fracture_line = 75 + 0.1 * (t.serotonin - 50)
    if t.pressure_band == "constrained":
        fracture_line -= 12
    t.mask_fracture = t.mask_strain >= fracture_line or t.cognitive_regime == "reactive"
    if t.mask_fracture:
        t.rules.append("MASK_FRACTURE_TRUE")

    # 5. Priority Arbitration (with time-based body vs mind tiebreaker)
    t.drives: list[dict[str, Any]] = []
    if t.context == "broadcast" and t.state.get("broadcast_persona"):
        t.drives.append({"drive_name": "broadcast_entertainment_control", "plain": "One pull is toward keeping the broadcast shaped and entertaining.", "circuit": "mind", "salience": clamp(88 - int(0.45 * t.stress))})
    t.intake_boost = int(0.2 * max(t.interest, t.release["reward"]))
    if t.psychology_profile:
        # The Realm's two pulls, in plain language, replace the old pair
        # that gave everyone a relabeled containment drive and the same
        # warm presence to compete with it.
        t.drives.extend(psychology_drives(
            t.psychology_profile, t.psychology_mode, t.state["bias_strength"],
            t.latent_hit_bonus, t.threat, t.interest,
            t.release["reward"], t.release["settling"], t.vasopressin))
    else:
        # No catalog, no invented psychology. The generic pair stays only
        # as the explicit fallback for hosts that turn the layer off.
        t.drives.append({"drive_name": f"realm_{t.active_realm_key}_containment", "plain": "One pull is toward containing what this pressure stirs up.", "circuit": "body", "salience": clamp(45 + int(0.4 * t.state["bias_strength"]) + int(0.3 * t.latent_hit_bonus))})
        t.drives.append({"drive_name": "warm_presence_and_intake", "plain": "One pull is toward warmth, presence, and taking something in.", "circuit": "mind", "salience": min(74, clamp(62 - int(0.3 * t.threat) + t.intake_boost))})
    t.wound = str(t.state.get("cognitive_bias") or "").split("—", 1)[0].strip().rstrip(".")
    t.gift = str(t.state.get("cognitive_gift") or "").split("—", 1)[0].strip().rstrip(".")
    t.closed_account = t.wound.startswith("Closed Account")
    # A named card wound gets its own drive. Without one, the Realm's
    # looping pull leads instead of a generic self_protection nobody authored.
    if t.bias_state == "DEFENSIVE_ACTIVE" and (t.wound or not t.psychology_profile):
        t.wound_slug = re.sub(r"[^a-z0-9]+", "_", t.wound.casefold()).strip("_")
        t.defensive_drive = f"defend_{t.wound_slug}" if t.wound_slug else "self_protection"
        if t.closed_account:
            t.defensive_drive = "deflect_and_protect_closed_file"
        # Vasopressin amplifies the defensive drive under threat and latent hits.
        # Her own wound, in her card's words, outranks the Realm's generic
        # looping pull whenever the card names one.
        t.drives.append({"drive_name": t.defensive_drive, "circuit": "body", "pull": "card",
                         "plain": (f"You protect {t.wound}, because that is where this actually lands for you."
                                   if t.wound else "One pull is toward protecting yourself from what is landing."),
                         "salience": clamp(55 + int(0.4 * t.threat) + 0.3 * max(0.0, t.vasopressin - 5))})

    t.drives.sort(key=lambda d: d["salience"], reverse=True)
    if len(t.drives) > 1 and abs(t.drives[0]["salience"] - t.drives[1]["salience"]) <= 5:
        c0, c1 = t.drives[0]["circuit"], t.drives[1]["circuit"]
        if c0 != c1:
            if t.time_pressure == "split_second" and c1 == "body":
                t.drives[0], t.drives[1] = t.drives[1], t.drives[0]
                t.rules.append("TIME_TIEBREAKER:SPLIT_SECOND->BODY")
            elif t.time_pressure == "deliberate" and c1 == "mind":
                t.drives[0], t.drives[1] = t.drives[1], t.drives[0]
                t.rules.append("TIME_TIEBREAKER:DELIBERATE->MIND")

    # Strip internal circuit tag before schema validation
    for drive in t.drives:
        drive.pop("circuit", None)

    t.winning_drive = t.drives[0]["drive_name"]
    t.salience_score = t.drives[0]["salience"]
    t.internal_friction = clamp(abs(t.drives[0]["salience"] - t.drives[1]["salience"]) if len(t.drives) > 1 else 0)
    t.internal_friction = clamp(100 - t.internal_friction) if len(t.drives) > 1 and t.drives[1]["salience"] >= 60 else clamp(int(0.4 * t.stress) + int(0.3 * t.latent_hit_bonus))
    if t.cognitive_regime == "reactive":
        t.arbitration_status = "bypassed_reactive"
    elif t.pressure_band == "constrained":
        t.arbitration_status = "constrained_deliberative"
    else:
        t.arbitration_status = "arbitrated"
    # Low serotonin lowers the bar for an impulse to override arbitration.
    # An urge can still preempt the winning drive inside the constrained band.
    if (t.urge and t.cognitive_regime != "reactive" and t.urge["strength"] >= 75 + 0.2 * (50 - t.serotonin)
            and t.urge["strength"] > t.salience_score and t.time_pressure != "deliberate"):
        t.arbitration_status = "impulse_override"
        t.winning_drive, t.salience_score = t.impulse, t.urge["strength"]
    if t.pressure_band == "constrained":
        for drive in t.drives:
            drive["band_weight"] = 1.0 if drive["drive_name"] == t.winning_drive else 0.35
        t.rules.append("SECONDARY_DRIVES_DOWNWEIGHTED")
    t.rules.append(f"ARBITRATION:{t.arbitration_status}:{t.winning_drive}")
