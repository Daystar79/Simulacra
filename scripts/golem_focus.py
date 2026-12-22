"""Golem's bodily pull on foreground attention."""

SUDDEN_PERCEPTION = 65
SUDDEN_PAIN = 45
PAIN_INCREASE = 25
SUDDEN_CUE = {"sight": "A sudden sight", "hearing": "A sudden sound", "touch": "A sudden contact",
              "smell": "A sudden smell", "taste": "A sudden taste"}


def attention_capture(tick):
    """Find the strongest new bodily interruption without changing bodily state."""
    if tick.activity == "sleeping":
        return None

    candidates = []
    previous_senses = tick.history.get("senses", {})
    for sense, perceived in tick.sensory_perception.items():
        if sense not in tick.stimulus.get("senses", {}):
            continue
        origin = perceived.get("provenance", {})
        prior = previous_senses.get(sense, {})
        if perceived["intensity"] < SUDDEN_PERCEPTION or (prior.get("sustained") and origin == prior.get("provenance")):
            continue
        candidates.append((perceived["intensity"], {"id": f"body:{sense}", "label": SUDDEN_CUE[sense]}))

    previous_pain = tick.history.get("physical_pain", tick.pain_baseline)
    if (("physical_pain" in tick.stimulus or "pain" in tick.stimulus)
            and tick.physical_pain >= SUDDEN_PAIN and tick.physical_pain - previous_pain >= PAIN_INCREASE):
        candidates.append((tick.physical_pain, {"id": "body:pain", "label": "Sudden physical pain"}))
    if candidates:
        return max(candidates, key=lambda item: item[0])[1]
    if tick.involuntary_response != "none" and tick.involuntary_response != tick.history.get("attention_reflex"):
        return {"id": "body:reflex", "label": "Your body's immediate protective reflex"}
    return None
