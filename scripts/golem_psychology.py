"""Realm psychology and expression, downstream of the body.

Three layers stay separate here, because mixing them is what got the Realms
cut in the first place:

- Sensation belongs to the somatic map in golem_somatic. Nothing in this
  module may invent a feeling or move a body number.
- Psychology comes from Framework/Psychology/realm_psychology.yaml. The
  Guide is a state machine for the soul, so a Realm here is a state and the
  pressures it exerts, never an identity: what the state draws attention
  to, the pulls it makes available, and whether the turn is looping, in
  passage, or honestly dormant. The shape taken is up to the person. Code
  lists the available shapes and never chooses one, and card wound, gift,
  defense posture, and authored inner text always win where they speak.
- Expression comes from realm_data.yaml, the old somatic catalog. It
  helped with initial states and that's still its honest job: defaults for
  how pressure may show, which this person may never have adopted. The body
  map is live sensation.

Python parses both catalogs once. A host model receives plain fields it can
render without knowing what a Realm is.
"""
from __future__ import annotations

import hashlib
import sys
from pathlib import Path
from typing import Any

_scripts_dir = str(Path(__file__).resolve().parent)
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import yaml

from golem_paths import REALM_DATA_PATH, REALM_PSYCHOLOGY_PATH

_CATALOG_CACHE: dict[Path, dict[str, Any]] = {}

# Expression appears only when something is actually happening. The old
# selector forced two catalog cues into every turn, quiet ones included,
# which is part of why the catalog lost its job.
EXPRESSION_STRESS_FLOOR = 20
SETTLING_FLOOR = 30


def _catalog(path: Path) -> dict[str, Any]:
    if path not in _CATALOG_CACHE:
        _CATALOG_CACHE[path] = yaml.safe_load(path.read_text(encoding="utf-8")) or {}
    return _CATALOG_CACHE[path]


def realm_psychology_catalog(supplied: dict[str, Any] | None = None) -> dict[str, Any]:
    """Supplied catalogs win, including an empty one, so tests and hosts can
    turn the layer off explicitly. None means load the framework file."""
    return _catalog(REALM_PSYCHOLOGY_PATH) if supplied is None else supplied


def realm_expression_catalog(supplied: dict[str, Any] | None = None) -> dict[str, Any]:
    """Same contract for the expression catalog. Older hosts that still pass
    realm_data keep working; hosts passing nothing get the framework file
    instead of silence."""
    return _catalog(REALM_DATA_PATH) if supplied is None else supplied


def bias_state_for(threat, latent_hit_bonus, unease, stress, interest, reward,
                   settling, attraction, active_realm_key, realm_hits) -> str:
    """The one defensive/generative decision, shared by affect and arbitration
    so the impulse and the drives can never disagree about which way the turn went."""
    if threat >= 30 or latent_hit_bonus >= 12 or unease >= 45 or stress >= 45:
        return "DEFENSIVE_ACTIVE"
    if (interest >= 35 or reward >= 30 or settling >= 30 or attraction >= 25
            or active_realm_key in realm_hits):
        return "GENERATIVE_ACTIVE"
    return "DORMANT"


def psychology_mode(bias_state: str, cognitive_regime: str) -> str:
    """Looping under defensive pressure, passage when something generative
    is actually moving, and dormant for quiet.

    Dormant is a real mode, not a polite name for passage. The Book of
    Remnants shows quiet loops everywhere, but a diagnostic book goes
    looking for loops, so it can't establish that quiet usually is one.
    Quiet alone proves neither passage nor looping, and the packet says so
    instead of inventing an impulse. Dormant isn't idle time, though, and
    it isn't nobody home: there is no truly idle time for a person, because
    the mind always runs and the body always feels. Quiet is a chosen
    moment — lying under a tree, pondering, reading — and dormant only
    means low pressure within one. Don't add an idle or solitude state.
    A reactive turn is looping pressure, though the impulse itself stays the body's — see affect."""
    if cognitive_regime == "reactive" or bias_state == "DEFENSIVE_ACTIVE":
        return "looping"
    if bias_state == "GENERATIVE_ACTIVE":
        return "passage"
    return "dormant"


# The packet says this in so many words, every turn, because a small model
# handed drives and signs will otherwise enact them as orders.
AGENCY_NOTE = (
    "This Realm is a state and a set of pressures, not identity or "
    "instructions. Impulses and drives are pulls you may follow, resist, "
    "or reshape; card, history, relationships, and present scene decide "
    "the shape taken. Possible signs are possibilities to check, not facts "
    "to enact, and the leading drive is the strongest pressure, not a "
    "chosen action. Realm, Remnant, shape, impulse, and drive labels in "
    "this packet are off-page machinery for rendering, never her "
    "self-knowledge: a person doesn't know the Gate she stands before "
    "when she chooses, and people don't know they carry Remnants, so "
    "don't put those labels in her mouth or thoughts unless her own "
    "history genuinely gave them to her. What she may notice, "
    "occasionally and usually late, is texture, in her own words. The "
    "mechanisms here carry no fixed sharpness either; her card, the "
    "scene, and her body set how sharp this moment is."
)


def realm_profile(catalog: dict[str, Any], realm_key: str) -> dict[str, Any] | None:
    realms = (catalog or {}).get("realms") or {}
    profile = realms.get(realm_key)
    return profile if isinstance(profile, dict) and profile.get("looping") else None


def hit_realm_key(realm_hits: dict[str, Any], active_realm_key: str) -> str:
    """Hardest hit wins for expression, as the old staging did. Ties break on
    the key so the result doesn't depend on dict order."""
    hits = {str(k): v for k, v in (realm_hits or {}).items()
            if isinstance(v, (int, float)) and not isinstance(v, bool) and v > 0}
    if not hits:
        return active_realm_key
    return sorted(hits, key=lambda k: (-hits[k], k))[0]


def psychology_drives(profile: dict[str, Any], mode: str, bias_strength: int,
                      latent_hit_bonus: int, threat: int, interest: float,
                      reward: float, settling: float, vasopressin: float = 5.0) -> list[dict[str, Any]]:
    """Real competing drives: both pulls stay on the table every turn, and
    pressure decides which one leads. Leading is all it means — arbitration
    ranks pressure, it doesn't choose an action for her. The salience math
    is shared, but what competes is the Realm's family of pulls; which shape
    a loop takes is hers, so shapes carry no salience at all."""
    # Vasopressin amplifies the defensive pull, as it always has. The body
    # constrains cognition; it just doesn't get to name her drives for her.
    looping = (36 + 0.25 * bias_strength + 0.3 * latent_hit_bonus + 0.25 * threat
               + 0.1 * max(0.0, vasopressin - 5))
    passage = 48 + 0.25 * max(interest, reward, settling) - 0.15 * threat
    if mode == "looping":
        looping += 12
    elif mode == "passage":
        passage += 6
    else:
        # Dormant: both pulls available, neither boosted, and the whole
        # field kept low. Quiet pressure shouldn't read as a contest.
        looping, passage = min(looping, 28.0), min(passage, 28.0)
    drives = []
    for pull, base, circuit in (("looping", looping, "body"), ("passage", passage, "mind")):
        for rank, drive in enumerate(profile[pull].get("drives") or []):
            drives.append({
                "drive_name": drive["name"],
                "plain": drive.get("plain", ""),
                "pull": pull,
                "circuit": circuit,
                "salience": max(0, min(100, round(base - 12 * rank))),
            })
    return drives


def psychology_block(profile: dict[str, Any], realm_key: str, mode: str,
                     bias_state: str, wound: str, gift: str,
                     defense_posture: str, latent: dict[str, Any] | None = None,
                     wheel_note: str = "") -> dict[str, Any]:
    """The packet field a small model renders from: a state, its pressures,
    and the shapes available, in plain sentences.

    Looping lists every shape the loop can take, opposite ones included,
    because one impulse can't hold flooding and arm's-length management at
    once and code must not pick between them. Dormant claims almost nothing:
    the lens, the quiet state, low pressure, and the transitions available
    if something does start moving."""
    block = {
        "realm": realm_key,
        "realm_name": profile.get("name", ""),
        "state": profile.get("name", ""),
        "mode": mode,
        "agency_note": AGENCY_NOTE,
        "lens": profile.get("perceptual_lens", ""),
        "core_struggle": profile.get("core_struggle", ""),
        "bias_state": bias_state,
        "defense_posture": defense_posture,
        # Wheel-level, not this Realm's shape: selection has a remainder,
        # the catalog names no contents, and code tracks no quantity.
        **({"selection_remainder": wheel_note} if wheel_note else {}),
    }
    if mode == "dormant":
        block.update({
            "pressure": "low",
            "quiet_state": profile.get("quiet_state", ""),
            "meaning": profile.get("quiet_state", ""),
            "available_transitions": ["looping", "passage"],
            # No wound or gift is answering, because nothing asked.
            "answering": {"side": "none", "name": "", "from_card": False},
        })
    else:
        active = profile[mode]
        other = profile["passage" if mode == "looping" else "looping"]
        answering = wound if mode == "looping" else gift
        block.update({
            "meaning": profile.get("threat_means" if mode == "looping" else "relief_on_passage", ""),
            "impulse": active.get("impulse", ""),
            "impulse_plain": active.get("impulse_plain", ""),
            "counter_impulse_plain": other.get("impulse_plain", ""),
            "outward": active.get("outward", ""),
            "possible_signs": list(active.get("possible_signs") or []),
            # Relief usually pays out inside the loop — a label dropping
            # tension, a room gone manageable — so both easings ride along
            # and neither gets to pose as proof of passage.
            "relief_in_the_loop": profile.get("relief_in_the_loop", ""),
            "relief_on_passage": profile.get("relief_on_passage", ""),
            "relief_caution": "Relief by itself doesn't prove passage; loops pay out too.",
            # The card names her wound and gift; the Realm only says which
            # side the pressure is on. An empty card leaves the state's own
            # struggle to speak.
            "answering": {
                "side": "wound" if mode == "looping" else "gift",
                "name": answering or profile.get("core_struggle", ""),
                "from_card": bool(answering),
            },
        })
        if profile.get("waiting_note"):
            # IX only, and only when an edge is actually in the turn. A
            # quiet season with no edge shouldn't get expiry pressure.
            block["waiting_note"] = profile["waiting_note"]
        if mode == "looping":
            # Pulls only. The catalog's shape names stay in the catalog,
            # because a name in the packet is a label a model can put in
            # her mouth, and she doesn't know she carries a Remnant. No
            # salience, rank, chosen flag, or edges to a next shape either:
            # edges would need a recorded starting shape, and continuity
            # belongs to her body, her ledger, and the people who remember.
            block["off_page_available_shape_pulls"] = [
                shape.get("pull", "") for shape in active.get("shapes") or []]
            block["shapes_note"] = ("Off-page machinery: every shape this loop can "
                                    "take, listed whole as pulls. None is claimed, "
                                    "ranked, or recorded, and the shape taken, if "
                                    "any, is hers and unnamed by her.")
    if latent:
        block["latent_activated"] = latent
    return block


def perceptual_warp(profile: dict[str, Any], mode: str, wound: str, gift: str) -> str:
    """A real warp, not a template with the label swapped in: the lens, then
    what this pressure can mean through it, then her own wound or gift by
    name. Dormant stops at lens and quiet, since nothing is answering."""
    if mode == "dormant":
        return " ".join(p for p in (profile.get("perceptual_lens", ""),
                                    profile.get("quiet_state", "")) if p)
    meaning = profile.get("threat_means" if mode == "looping" else "relief_on_passage", "")
    named = wound if mode == "looping" else gift
    parts = [profile.get("perceptual_lens", ""), meaning]
    if named:
        parts.append(f"Her own {'wound' if mode == 'looping' else 'gift'}, {named}, is where this pressure lands.")
    return " ".join(part for part in parts if part)


def expression_tier(stress: int, settling: float) -> str:
    """Release is a real tier now. The old code only ever emitted micro,
    moderate, or macro, so easing had no expression of its own."""
    if settling >= SETTLING_FLOOR and stress < 35:
        return "release"
    return "macro" if stress >= 65 else ("moderate" if stress >= 35 else "micro")


def select_expression_cues(catalog: dict[str, Any], realm_key: str, tier: str,
                           recent_cues: list[str], seed_str: str,
                           exclude_extra: set[str] | None = None) -> list[str]:
    """Adapted from the pre-82ca005 selector, with one deliberate change.

    The old code excluded staging and dialogue cues because it was claiming
    sensation, and "echo other's speech" isn't a sensation. This layer is
    expression, so those cues belong here. Card exclusions still win."""
    realms = (catalog or {}).get("realms") or {}
    profile = realms.get(realm_key) or realms.get("X")
    if not profile:
        return []
    excluded = exclude_extra or set()
    tier_pool = [c for c in profile.get(tier, []) if c not in excluded]
    pool = list(tier_pool)
    for other in ("micro", "moderate", "macro", "release"):
        if other != tier:
            pool.extend(c for c in profile.get(other, []) if c not in excluded and c not in pool)
    if not pool:
        return []
    fresh = [c for c in tier_pool if c not in recent_cues]
    if not fresh:
        fresh = [c for c in pool if c not in recent_cues] or pool
    idx = int(hashlib.sha256(seed_str.encode("utf-8")).hexdigest(), 16) % len(fresh)
    chosen = [fresh[idx]]
    if len(fresh) > 1:
        chosen.append(fresh[(idx + 1) % len(fresh)])
    return chosen


def expression_block(catalog: dict[str, Any], realm_key: str, stress: int,
                     settling: float, realm_hits: dict[str, Any],
                     recent_cues: list[str], seed_str: str,
                     excluded: set[str]) -> dict[str, Any]:
    """How pressure shows, beside sensation and never inside it. Below the
    salience floor the cues stay empty, because a quiet turn can be quiet."""
    realms = (catalog or {}).get("realms") or {}
    profile = realms.get(realm_key) or realms.get("X") or {}
    tier = expression_tier(stress, settling)
    salient = stress >= EXPRESSION_STRESS_FLOOR or bool(realm_hits) or settling >= SETTLING_FLOOR
    cues = (select_expression_cues(catalog, realm_key, tier, recent_cues, seed_str, excluded)
            if salient and profile else [])
    return {
        "realm": realm_key,
        "realm_name": profile.get("name", ""),
        "tier": tier,
        "cues": cues,
        "vocal_behavior": (profile.get("vocal_behavior") or {}).get(tier, "") if cues else "",
        "zone": profile.get("zone", ""),
        "note": ("Initial-state defaults for how pressure may show — not a sensation, and "
                         "not necessarily habits this person ever adopted. Omit or replace them "
                         "where card, history, or scene say otherwise; the body map is live sensation."),
    }
