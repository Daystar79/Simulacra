"""Realm psychology, downstream of the body.

Two layers stay separate here, because mixing them is what got the Realms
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
There is no expression layer, and that's deliberate (Rob, 2026-12-21). The
old Realm somatic cues existed because originally the body wasn't mapped
and somatic state didn't exist. Now the body map owns sensation, so a
catalog cue beside a real body state would only repeat it, contradict it,
or invent a tell nobody measured. Body and her own accumulated habits own
expression; if a small model renders flat, the fix is plainer rendering of
the actual body state, not a second fictional body. Don't rewire
realm_data.yaml's cues into a tick.

Rob's eight rulings of 2026-12-21 govern this module, and several of them
are things code must not do:

1. No chosen or inferred shape. She doesn't know the Gate she stands
   before, so code lists pulls and records nothing about which one she took.
2. No idle or solitude state. Quiet is a chosen moment; dormant means low
   pressure within one.
3. Selection has a remainder, at Wheel level. No contents, no quantity.
4. A fire dies passively in the loop, and quiet keeps its own words.
5. Mechanisms here, edge from context. No intensity variants, because code
   doesn't decide how it felt.
6. Fear stays full price. No mastery, no discount for prior crossings, no
   treating what-ifs as errors, and no timer on a door.
7. No edges between shapes. Remnants are carried unknowingly, so body,
   ledger, and the people who remember carry continuity, and shape names
   stay off the page.
8. No somatic expression defaults in the live packet, per above.

realm_psychology_notes.md carries each ruling with its reasoning. Python
parses the catalog once, and a host model receives plain fields it can
render without knowing what a Realm is.
"""
from __future__ import annotations

import sys
from pathlib import Path
from typing import Any

_scripts_dir = str(Path(__file__).resolve().parent)
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import yaml

from golem_paths import REALM_PSYCHOLOGY_PATH

_CATALOG_CACHE: dict[Path, dict[str, Any]] = {}



def _catalog(path: Path) -> dict[str, Any]:
    if path not in _CATALOG_CACHE:
        _CATALOG_CACHE[path] = yaml.safe_load(path.read_text(encoding="utf-8")) or {}
    return _CATALOG_CACHE[path]


def realm_psychology_catalog(supplied: dict[str, Any] | None = None) -> dict[str, Any]:
    """Supplied catalogs win, including an empty one, so tests and hosts can
    turn the layer off explicitly. None means load the framework file."""
    return _catalog(REALM_PSYCHOLOGY_PATH) if supplied is None else supplied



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
# This note ships in the model packet, so it can't name the machinery it
# asks the model to keep off the page. Absence does that work: Realm, mode,
# and identifiers stay in the stored snapshot (see projection), and what's
# left here is only how to hold the pressures.
AGENCY_NOTE = (
    "These are pressures, not identity or instructions. "
    "The pulls here are ones you may follow, resist, or reshape; your "
    "history, relationships, and the present scene decide what you do. "
    "Possible signs are possibilities to check, not facts to enact, and "
    "the strongest pressure is not a chosen action. People rarely know "
    "why an old pattern has hold of a moment while it's happening, so "
    "don't diagnose yourself or name a classification unless your own "
    "history genuinely gave you those words. What you may notice, "
    "occasionally and usually late, is texture, in your own words. "
    "The mechanisms here carry no fixed sharpness either; your history, "
    "the scene, and your body set how sharp this moment is."
)


def realm_profile(catalog: dict[str, Any], realm_key: str) -> dict[str, Any] | None:
    realms = (catalog or {}).get("realms") or {}
    profile = realms.get(realm_key)
    return profile if isinstance(profile, dict) and profile.get("looping") else None


def hit_realm_key(realm_hits: dict[str, Any], active_realm_key: str) -> str:
    """Hardest hit wins for latent coloring. Ties break on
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
            "relief_caution": "Relief by itself doesn't tell you which kind it was; the old way pays out too.",
            # The card names her wound and gift; the Realm only says which
            # side the pressure is on. Without a card name there is no name:
            # repeating the core struggle would invent a wound, or give the
            # gift side a wound-shaped sentence.
            "answering": {
                "side": "wound" if mode == "looping" else "gift",
                "name": answering,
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
            block["shapes_note"] = ("Every way this pressure can come out, "
                                    "listed whole as pulls. None is claimed, "
                                    "ranked, or recorded, and whatever you do "
                                    "with them is yours and unnamed by you.")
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


