"""Somatic cue staging and body-region mapping.

Regional sensations drive the live cues and six-zone snapshot.
"""
from __future__ import annotations

import sys
from pathlib import Path

_scripts_dir = str(Path(__file__).resolve().parent)
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import re

from golem_physiology import GENITAL_RESPONSE_SITES, THERMAL_BASELINE, clamp


ZONE_MAP = {
    "Z1": "Z1_Cranial_Ocular",
    "Z2": "Z2_Vocal_Cervical",
    "Z3": "Z3_Thoracic_Respiratory",
    "Z4": "Z4_Abdominal_Visceral",
    "Z5": "Z5_Pelvic_Kinesthetic",
    "Z6": "Z6_Peripheral_Grounding",
}

# Seconds of residual noticeability, seconds of adaptation to a steady source,
# perception gain during sleep, and neutral physical descriptors.
SENSE_PROFILES = {
    "sight": (2, 20, 0.0, {"light", "darkness", "contrast", "color", "motion", "pattern"}),
    "hearing": (4, 30, 0.35, {"tone", "voice", "rhythm", "rumble", "sharp", "muffled"}),
    "smell": (18, 25, 0.15, {"floral", "earthy", "smoky", "pungent", "sweet", "sour"}),
    "taste": (35, 60, 0.0, {"sweet", "sour", "salty", "bitter", "umami"}),
    "touch": (8, 45, 0.3, {"pressure", "vibration", "texture", "warmth", "cold", "movement", "gentle"}),
}


def sensory_sensitivity(card):
    settings = card.get("sensory_sensitivity", {})
    if (not isinstance(settings, dict) or settings.keys() - SENSE_PROFILES.keys()
            or any(type(value) is not int or not 0 <= value <= 200 for value in settings.values())):
        raise ValueError("sensory_sensitivity must map known senses to integer gains from 0 to 200")
    return dict(settings)


def sensory_sample(observation, path, qualities, *, extra=()):
    if not isinstance(observation, dict) or observation.keys() - {"intensity", "quality", "cues", *extra}:
        raise ValueError(f"{path} requires intensity and accepts only documented observation fields")
    intensity = observation.get("intensity")
    quality = observation.get("quality")
    if type(intensity) is not int or not 0 <= intensity <= 100:
        raise ValueError(f"{path}.intensity must be an integer from 0 to 100")
    if quality is not None and (not isinstance(quality, str) or quality not in qualities):
        raise ValueError(f"{path}.quality must be one of {', '.join(sorted(qualities))}")
    cues = observation.get("cues", [])
    if not isinstance(cues, list) or len(cues) > 3 or any(
        not isinstance(cue, str) or not 1 <= len(cue.strip()) <= 48
        or not re.fullmatch(r"[^\W_]+(?:[ '’\-][^\W_]+)*", cue.strip())
        for cue in cues
    ):
        raise ValueError(f"{path}.cues accepts up to three short sensory names")
    return intensity, quality, list(dict.fromkeys(cue.strip().casefold() for cue in cues))


def advance_senses(observations, previous, elapsed_seconds, sensitivity, *, provenance, asleep=False):
    """Advance sensory traces before applying observations at this tick."""
    if not isinstance(observations, dict) or observations.keys() - SENSE_PROFILES.keys():
        raise ValueError("senses must map sight, hearing, smell, taste, or touch to observations")
    traces, perceptions, fresh_cues = {}, {}, []
    for sense, (decay, adaptation, sleep_gain, qualities) in SENSE_PROFILES.items():
        old = previous.get(sense, {})
        contact = {key: old[key] for key in ("region", "contact") if key in old}
        source = old.get("source", 0)
        quality = old.get("quality")
        cues = old.get("cues", [])
        sustained = old.get("sustained", False)
        floor = source * 0.25 if sustained else 0
        half_life = adaptation if sustained else decay
        level = floor + (old.get("level", 0) - floor) * 2 ** (-elapsed_seconds / half_life)
        if sense in observations:
            observation = observations[sense]
            extra = ("sustained", "aroma") if sense == "taste" else ("sustained",)
            if sense == "touch":
                extra += ("region", "contact")
            intensity, new_quality, new_cues = sensory_sample(observation, f"senses.{sense}", qualities, extra=extra)
            new_contact = {}
            if sense == "touch":
                region = observation.get("region", "skin")
                if not isinstance(region, str) or (
                    region != "skin" and re.sub(r"^(left|right)_", "", region) not in REGION_ZONE
                ):
                    raise ValueError("senses.touch.region must name a known body region")
                kind = observation.get("contact", "unspecified")
                if kind not in ("person", "object", "unspecified"):
                    raise ValueError("senses.touch.contact must be person, object, or unspecified")
                new_contact = {"region": region, "contact": kind}
            continuous = observation.get("sustained", False)
            if type(continuous) is not bool:
                raise ValueError(f"senses.{sense}.sustained must be a boolean")
            same_contact = intensity == source and new_quality == quality and new_contact == contact
            if not (sustained and continuous and same_contact):
                level = intensity
            new_observation = not (
                sustained and continuous and same_contact and new_cues == cues
            )
            if sense == "touch" and same_contact and new_cues == cues and provenance.get("event_id"):
                prior = old.get("provenance", {})
                if prior.get("event_id") == provenance["event_id"] and prior.get("at") == provenance.get("at"):
                    new_observation = False
            contact = new_contact
            source, quality, sustained, cues = intensity, new_quality, continuous, new_cues
        else:
            new_observation = False
        if level < 0.5:
            continue
        origin = provenance if new_observation else old.get("provenance")
        traces[sense] = {"source": source, "level": level, "quality": quality, "sustained": sustained, **contact,
                         **({"cues": cues} if cues else {}), **({"provenance": origin} if origin else {})}
        gain = sensitivity.get(sense, 100) / 100 * (sleep_gain if asleep else 1)
        intensity = clamp(level * gain)
        if intensity >= 5:
            perceptions[sense] = {"intensity": intensity, **contact, **({"quality": quality} if quality else {}),
                                  **({"cues": cues} if cues else {}), **({"provenance": origin} if origin else {})}
            if sense == "touch" and new_observation:
                perceptions[sense]["new_contact"] = True
            if new_observation:
                fresh_cues.extend(cues)

    # A new mouth sample supersedes its previous aroma. Ambient smells
    # run on their own trace and are never mixed into a food sample.
    odor_decay, _, _, odor_qualities = SENSE_PROFILES["smell"]
    if "taste" in observations:
        aroma = observations["taste"].get("aroma", {"intensity": 0})
        aroma_level, aroma_quality, aroma_cues = sensory_sample(aroma, "senses.taste.aroma", odor_qualities)
        aroma_origin = provenance
    else:
        aroma = previous.get("food_aroma", {})
        aroma_level = aroma.get("level", 0) * 2 ** (-elapsed_seconds / odor_decay)
        aroma_quality = aroma.get("quality")
        aroma_cues = aroma.get("cues", [])
        aroma_origin = aroma.get("provenance")
    flavor = None
    if aroma_level >= 0.5:
        traces["food_aroma"] = {"level": aroma_level, "quality": aroma_quality,
                                **({"cues": aroma_cues} if aroma_cues else {}),
                                **({"provenance": aroma_origin} if aroma_origin else {})}
        if not asleep:
            sensed_aroma = clamp(aroma_level * sensitivity.get("smell", 100) / 100)
            taste = perceptions.get("taste", {})
            # Basic tastes and aroma contribute separately on a bounded scale.
            strength = clamp(0.45 * taste.get("intensity", 0) + 0.55 * sensed_aroma)
            if strength >= 5:
                flavor = {"intensity": strength, "taste_intensity": taste.get("intensity", 0),
                          "aroma_intensity": sensed_aroma}
                origins = {}
                if taste.get("provenance"):
                    origins["taste"] = taste["provenance"]
                if sensed_aroma >= 5 and aroma_origin:
                    origins["aroma"] = aroma_origin
                if origins:
                    flavor["provenance"] = origins
                if taste.get("quality"):
                    flavor["taste_quality"] = taste["quality"]
                if sensed_aroma >= 5 and aroma_quality:
                    flavor["aroma_quality"] = aroma_quality
                if sensed_aroma >= 5 and aroma_cues:
                    flavor["aroma_cues"] = aroma_cues
                    if "taste" in observations:
                        fresh_cues.extend(aroma_cues)
    return traces, perceptions, flavor, list(dict.fromkeys(fresh_cues))


def parse_realm_num(focus_str: str) -> str:
    m = re.search(r"\b(I|II|III|IV|V|VI|VII|VIII|IX|X)\b", str(focus_str))
    return m.group(1) if m else "X"



# Regions refine the six coarse zones used by existing cards and snapshots.
SOMATIC_ZONES = {
    "Z1_Cranial_Ocular": "scalp head face forehead temple brow eyelid eye ear nose cheek jaw mouth lip tongue teeth",
    "Z2_Vocal_Cervical": "neck nape throat larynx",
    "Z3_Thoracic_Respiratory": "chest breast nipple areola sternum collarbone ribs lungs heart diaphragm shoulder_blade upper_back back",
    "Z4_Abdominal_Visceral": "abdomen lower_abdomen stomach gut solar_plexus flank lower_back",
    "Z5_Pelvic_Kinesthetic": "pelvis hip groin genitals pelvic_floor perineum clitoris labia vagina penis scrotum bladder buttock tailbone",
    "Z6_Peripheral_Grounding": "shoulder upper_arm elbow forearm wrist hand palm knuckle fingertip finger thumb thigh inner_thigh knee shin calf ankle foot arch heel sole toe",
}
REGION_ZONE = {region: zone for zone, regions in SOMATIC_ZONES.items() for region in regions.split()}



def arousal_sensations(arousal, sexual_arousal, sites):
    """Localize this tick's two response levels, preserving the coarse pelvic signal."""
    # General autonomic activation can be felt after exertion or alarm.
    yield "heart", "noticeable heartbeat", clamp(0.8 * (arousal - 45))
    yield "diaphragm", "quicker breathing", clamp(0.55 * (arousal - 50))
    if not sexual_arousal:
        return
    yield "pelvis", "arousal", sexual_arousal
    # Thresholds keep a faint response local. Intensities are simulation scales.
    shared = (
        ("pelvic_floor", "tension", 10, 0.65), ("perineum", "fullness", 18, 0.50),
        ("lower_abdomen", "warmth", 25, 0.55), ("inner_thigh", "tension", 45, 0.45),
        ("nipple", "sensitivity", 55, 0.45),
    )
    for region, sensation, threshold, gain in shared:
        yield region, sensation, clamp((sexual_arousal - threshold) * gain)
    for region in sites:
        sensation, threshold, gain = GENITAL_RESPONSE_SITES[region]
        yield region, sensation, clamp((sexual_arousal - threshold) * gain)


def tactile_sensations(touch, legacy_contact, comfort):
    """Map only the contacted site. A legacy scalar has no location."""
    if touch:
        region = touch.get("region", "skin")
        quality = touch.get("quality", "contact")
        yield region, quality, touch["intensity"]
        if comfort and quality != "warmth":
            yield region, "warmth", clamp(0.5 * comfort)
        if comfort:
            yield region, "easing tension", clamp(0.35 * comfort)
    elif legacy_contact:
        yield "skin", "contact", clamp(legacy_contact)


def thermal_sensations(body_temperature):
    """Diffuse surface layer: skin registers core warmth or chill."""
    delta = body_temperature - THERMAL_BASELINE
    if delta >= 10:
        yield "skin", "warmth", clamp(delta)
    elif delta <= -10:
        yield "skin", "chill", clamp(-delta)


def somatic_map(stimulus, body_signals, warnings=None):
    """Merge inferred and scene-local sensations without losing coexisting sensations.

    Malformed scene observations are dropped with a recorded warning instead
    of failing the whole tick; pass a list as `warnings` to collect them.
    """
    regions = {}
    for region, sensation, intensity in body_signals:
        if intensity:
            regions.setdefault(region, {})[sensation] = intensity
    observations = stimulus.get("somatic_map", {})
    if not isinstance(observations, dict):
        if warnings is not None:
            warnings.append("somatic_map ignored: must map body regions to sensations")
            observations = {}
        else:
            raise ValueError("somatic_map must map body regions to sensations")
    for location, sensations in observations.items():
        region = re.sub(r"^(left|right)_", "", location) if isinstance(location, str) else ""
        if region not in REGION_ZONE and location not in ("skin", "whole_body"):
            if warnings is not None:
                warnings.append(f"Unknown somatic region ignored: {location}")
                continue
            raise ValueError(f"Unknown somatic region: {location}")
        if not isinstance(sensations, dict):
            if warnings is not None:
                warnings.append(f"somatic_map.{location} ignored: must map sensation names to intensities")
                continue
            raise ValueError("Each somatic region must map sensation names to intensities")
        for name, value in sensations.items():
            if not isinstance(name, str) or not name.strip() or type(value) is not int or not 0 <= value <= 100:
                if warnings is not None:
                    warnings.append(f"somatic_map.{location}.{name} ignored: needs a name and integer intensity from 0 to 100")
                    continue
                raise ValueError("A sensation requires a name and integer intensity from 0 to 100")
            if value:
                regions.setdefault(location, {})[name] = value
            elif location in regions:
                regions[location].pop(name, None)
    return {location: sensations for location, sensations in regions.items() if sensations}



def body_cues(mapped_body, recent, excluded, observations):
    """Choose salient sensations across distinct zones, retaining laterality."""
    candidates = []
    for region, sensations in mapped_body.items():
        zone = REGION_ZONE.get(re.sub(r"^(left|right)_", "", region))
        for sensation, intensity in sensations.items():
            # Low background fatigue or discomfort can remain on the map quietly.
            if zone is None and intensity < 20 and sensation not in observations.get(region, {}):
                continue
            site = region.replace("_", " ")
            cue = f"{sensation} ({site})"
            candidates.append((intensity, cue, zone, sensation))
    # Within a similar intensity range, rotate away from recently emitted cues.
    candidates.sort(key=lambda item: (-(item[0] // 10), item[1] in recent, -item[0], item[1]))
    cues, zones, selected_sites = [], [], set()
    for _, cue, zone, sensation in candidates:
        if zone and zone not in zones:
            zones.append(zone)
        if len(cues) < 2 and zone not in selected_sites and cue not in excluded and sensation not in excluded:
            cues.append(cue)
            selected_sites.add(zone)
    # Quiet breathing and contact with support provide two zones at rest.
    for zone in (ZONE_MAP["Z3"], ZONE_MAP["Z6"]):
        if len(zones) < 2 and zone not in zones:
            zones.append(zone)
    return cues, zones
