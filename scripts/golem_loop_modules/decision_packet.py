"""Conservative repairs at the model boundary. All results still go through resolve."""
from __future__ import annotations

import json
import re


BODY_STIMULUS_FIELDS = {
    "food_intake", "exertion", "physical_pain", "pain", "emotional_distress",
    "cold_exposure", "heat_exposure", "noise_exposure", "bright_light_exposure",
    "threat_level", "social_pressure", "somatic_map", "emotions",
    "physical_pleasure", "sexual_pleasure", "sexual_arousal",
    "social_comfort", "playful_stimulation", "visceral_comfort",
    "tactile_contact", "thermal_contact", "senses",
    "musculoskeletal_soreness", "ocular_fatigue", "headache",
}


class PacketError(ValueError):
    """Schema-only correction suitable for sending to a model without echoing private text."""


def _unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise PacketError("Duplicate JSON field. Supply each field exactly once.")
        result[key] = value
    return result


def _invalid_number(_):
    raise PacketError("Use finite JSON numbers.")


_DECODER = json.JSONDecoder(object_pairs_hook=_unique, parse_constant=_invalid_number)
_FENCE = re.compile(r"```(?:json)?\s*(.*?)\s*```", re.IGNORECASE | re.DOTALL)
_INLINE = "\uE000"
_TAG = re.compile(r"\[/?think\]|</?think>", re.IGNORECASE | re.ASCII)
_TOKEN = re.compile(r'"(?:[^"\\]|\\.)*"|[{}\[\],:]|[^\s"{}\[\],:]+|\S')
_KEY = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")


def _strip_blocks(text):
    if not _TAG.search(text):
        return text.strip()
    tags = iter(_TAG.finditer(text))
    parts = []
    cursor = 0
    quoted = escaped = False
    for opening in tags:
        closing = next(tags, None)
        if ("/" in opening[0] or closing is None or "/" not in closing[0]
                or opening[0][0] != closing[0][0]):
            raise PacketError("Unbalanced or nested [THINK] block. Return only the decision.")
        part = text[cursor:opening.start()]
        parts.append(part)
        for char in part:
            if escaped:
                escaped = False
            elif char == '"':
                quoted = not quoted
            elif quoted and char == "\\":
                escaped = True
        if escaped:
            raise PacketError("[THINK] interrupts a JSON escape.")
        if quoted:
            private = text[opening.end():closing.start()]
            if '"' in re.sub(r"\\.", "", private):
                raise PacketError("A private block crosses JSON string boundaries.")
            parts.append(_INLINE)
        else:
            parts.append(" ")  # Never fuse adjacent numbers.
        cursor = closing.end()
    parts.append(text[cursor:])
    return "".join(parts).strip()


def _clean_inline(value, path=()):
    """Never splice identifiers, keys or executable choices across private blocks."""
    if isinstance(value, dict):
        for key, child in value.items():
            if _INLINE in key:
                raise PacketError("Keep private blocks outside JSON keys.")
            value[key] = _clean_inline(child, path + (key,))
    elif isinstance(value, list):
        for child in value:
            _clean_inline(child, path + ("[]",))
    elif isinstance(value, str) and _INLINE in value:
        if path not in (("reply",), ("presentation", "does"),
                        ("presentation", "emotion"), ("presentation", "tell"),
                        ("presentation", "feels"), ("presentation", "says")):
            raise PacketError("Keep private blocks outside structured values.")
        return value.replace(_INLINE, "")
    return value


def _repair_syntax(text):
    """Preserve strings verbatim. Never supply a missing value or close a fragment."""
    tokens = _TOKEN.findall(text)
    out = []
    for i, token in enumerate(tokens):
        after = tokens[i + 1] if i + 1 < len(tokens) else None
        prev = out[-1] if out else None
        ends_value = prev is not None and prev not in ("{", "[", ",", ":")
        if token == '"':
            raise PacketError("Unterminated quotation. Return a complete JSON object.")
        if token == "," and after in ("}", "]") and ends_value:
            continue
        if after == ":" and (_KEY.fullmatch(token) or token.startswith('"')):
            if ends_value:
                out.append(",")
            if not token.startswith('"'):
                token = json.dumps(token)
        out.append(token)
    return " ".join(out)


def _move(src, key, dst, target):
    if key in src:
        if target in dst:
            raise PacketError(f"Conflicting {target} fields. Supply one value.")
        dst[target] = src.pop(key)


def _object(parent, key):
    child = parent.setdefault(key, {})
    if not isinstance(child, dict):
        raise PacketError(f"Supply {key} as one object.")
    return child


def _normalize(data):
    # A single named envelope may carry binding IDs beside the decision.
    for wrapper in ("decision", "response", "result"):
        if wrapper not in data:
            continue
        inner = data.pop(wrapper)
        if not isinstance(inner, dict) or data.keys() - {"id", "event_id", "character_id"}:
            raise PacketError("Return one decision without competing wrappers or sibling choices.")
        for key in list(data):
            _move(data, key, inner, key)
        data = inner
        break
    data.pop("_think", None)
    if data.keys() & {"decision", "response", "result", "decisions", "choices"}:
        raise PacketError("Return one decision without nested or multiple candidates.")
    for key, target in (("event_id", "id"), ("bodyCheck", "body_check"), ("dialogue", "reply")):
        _move(data, key, data, target)

    # Only public presentation fields belong here. Never turn an action
    # description into an activity, tool request or physiological effect.
    for field in ("does", "says", "feels"):
        if field in data:
            _move(data, field, _object(data, "presentation"), field)
    if "presentation" in data:
        public = _object(data, "presentation")
        _move(public, "reply", public, "says")
        _move(public, "body_check", data, "body_check")
        if "reply" in data:
            _move(data, "reply", public, "says")

    if "experience" in data:
        exp = _object(data, "experience")
        if "body_check" in exp:
            _move(exp, "body_check", data, "body_check")
            if not exp:
                del data["experience"]
    for key in ("ate", "slept", "sensation", "peaked"):
        if key in data:
            _move(data, key, _object(data, "body_check"), key)
    if "body_check" in data:
        report = _object(data, "body_check")
        for key in ("ate", "slept", "peaked"):
            value = report.get(key)
            if isinstance(value, str) and value.strip().lower() in ("true", "false"):
                report[key] = value.strip().lower() == "true"

        # Never promote a stray value to an effect without an explicit
        # corresponding assertion. The resolver validates the entire report.
        def relocate(source, key):
            fields = {key} if key != "stimulus" else _object(source, key).keys()
            if not fields or fields - BODY_STIMULUS_FIELDS:
                return
            if "food_intake" in fields and report.get("ate") is not True:
                return
            if fields - {"food_intake"} and report.get("sensation") != "felt":
                return
            experience = _object(data, "experience")
            if key == "stimulus":
                _move(source, key, experience, key)
            else:
                _move(source, key, _object(experience, "stimulus"), key)

        if "stimulus" in data:
            relocate(data, "stimulus")
        for key in sorted(BODY_STIMULUS_FIELDS.intersection(data)):
            relocate(data, key)
        exp = data.get("experience", {})
        # experience.food_intake already has a supported meaning.
        for key in sorted(BODY_STIMULUS_FIELDS.intersection(exp) - {"food_intake"}):
            relocate(exp, key)

    exp = data.get("experience", {})
    if "stimulus" in exp:
        stimulus = _object(exp, "stimulus")
        if "food_intake" in exp and "food_intake" in stimulus:
            raise PacketError("Supply food_intake in one place only.")
    return data


def parse_decision_packet(packet):
    """Decode one model response, keeping ordinary event and settings readers strict."""
    if isinstance(packet, dict):
        packet = json.dumps(packet, ensure_ascii=False)
    if not isinstance(packet, str):
        raise PacketError("Host must return a decision object.")
    if _INLINE in packet:
        raise PacketError("Remove reserved private-use delimiters.")
    text = _strip_blocks(packet)
    fence = _FENCE.fullmatch(text)
    if fence:
        text = fence[1]
    try:
        try:
            data = _DECODER.decode(text)
        except json.JSONDecodeError:
            data = _DECODER.decode(_repair_syntax(text))
        # Reject escaped private delimiters and out-of-range numbers.
        encoded = json.dumps(data, allow_nan=False)
    except PacketError:
        raise
    except (ValueError, RecursionError) as exc:
        raise PacketError("Return one complete JSON object. Check quoting and separators.") from exc
    if _TAG.search(encoded):
        raise PacketError("Remove encoded private tags from the decision.")
    if not isinstance(data, dict):
        raise PacketError("Decision must be a JSON object.")
    data = _normalize(data)
    return _clean_inline(data) if _INLINE in text else data
