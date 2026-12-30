"""Event queue, body tick execution, post-decision appraisal, and turn resolution."""

from __future__ import annotations

import json
import re
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import golem  # noqa: E402
import golem_time  # noqa: E402
import golem_voice  # noqa: E402
import goal_evolution  # noqa: E402
import relationship_memory  # noqa: E402
from golem_loop_modules import behavior, db as db_mod, dreams, drives, focus, initiative, operator_queue, reading, recall, residue, world
from golem_loop_modules.decision_packet import BODY_STIMULUS_FIELDS, PacketError
from golem_loop_modules.activities import (  # noqa: E402
    active_activity, apply_activity_decision, missed_activity_completion, recover_missed_activity_completion,
)
from golem_loop_modules.cache import (  # noqa: E402
    build_identity_anchor,
    cached_identity,
    extract_memory_cues,
    load_cached_character,
    runtime_config,
)
from golem_loop_modules.db import ensure_activity_schema, last_incoming, pending_log_entries  # noqa: E402
from golem_loop_modules.learning import (  # noqa: E402
    RECENT_LIMIT,
    contextual_forecast,
    ensure_episode_index,
    expectation_dimensions,
    index_episode,
    next_expectation,
    recall_past_episodes,
    recall_stored_memories,
    record_contextual_expectation,
    relevant_expectations,
    relevant_learned_observations,
    scores,
    topic_key,
)
from golem_loop_modules.projection import (  # noqa: E402
    body_echo,
    compact_recent_events,
    is_tuck_in,
    message_text,
    repeated_action_pattern,
    repeated_reply_pattern,
    resolve_relationship_target,
)

ACTIVE_MEMORY_WINDOW_SECONDS = 2 * 60 * 60
MEMORY_FOLLOW_UP_SECONDS = 5 * 60

# On-page hygiene: framework vocabulary must never leak into rendered dialogue.
SYSTEM_TERMS = (
    "polyvagal", "ventral_grounded", "sympathetic_mobilized", "dorsal_freeze", "dissociated_tunnel",
    "defensive_active", "generative_active", "bypassed_reactive", "arbitrated", "mask_fracture",
    "mask_strain", "cognitive_regime", "constrained_deliberative", "pressure_band",
    "autonomic_surge", "internal_friction", "salience",
    "somatic_map", "priority_arbitration", "subconscious_visceral_truth", "conscious_rationalization",
    "sensory_tunneling", "defense_posture", "relational_momentum", "psychosomatic",
)

# Calm concession markers that a character under acute pressure cannot produce.
CONCESSION_PATTERNS = (
    r"\byou(?:'re| are) right\b", r"\bi was wrong\b", r"\bfair enough\b", r"\bi concede\b",
    r"\byou convinced me\b", r"\bi see your point\b", r"\bthat makes sense\b",
    r"\bi'?ll do what you (?:say|want)\b", r"\bi'?ll go along with (?:it|you|that)\b",
    r"\bi'?ll change my mind\b",
)

SLEEP_ONSET = re.compile(
    r"(?:I |she |he |they )?(?:falls? asleep|drifts? off(?: to sleep)?|go(?:es)? to sleep)[.!]?",
    re.IGNORECASE,
)

# Needs keep score honestly; pressure makes them felt, never compulsory. A need
# above the first threshold becomes *pressing* and is surfaced as a first-class
# somatic cue; crossing the acute band escalates its salience. The character
# keeps every right to override, now on the record as a decision.
PRESSING_NEED_BANDS = {
    "sleep_debt": (24, 48),
    "hunger": (60, 80),
    "fatigue": (60, 80),
}
PRESSING_NEED_CUES = {
    "sleep_debt": (
        "You are owed sleep, and drowsiness rides under every thought.",
        "You are badly owed sleep; your body demands it even if you choose otherwise.",
    ),
    "hunger": (
        "Hunger sits in the stomach and colors attention; eating would help.",
        "Hunger is hard to set aside now; your body insists.",
    ),
    "fatigue": (
        "Fatigue weighs on the limbs and slows deliberate effort.",
        "Fatigue has gone past ordinary tiredness; effort costs visibly more than it should.",
    ),
}
# A need pressing longer than this raises a host-side operator flag, visible at
# the desk (status), never injected into the character's room.
OPERATOR_FLAG_AFTER_HOURS = 6.0


def render_presentation(presentation):
    """Render structured character choices into the canonical live reply layout."""
    # Canonical fields match the Rust runtime (icarus-host contract):
    # does / emotion / tell / says, with legacy `feels` accepted and rendered
    # as its own marked line after `tell`.
    opening_fields = ("does", "emotion", "tell", "feels")
    if not isinstance(presentation, dict):
        raise PacketError("presentation must be an object with optional does, emotion, tell, and says text")
    if set(presentation) - {*opening_fields, "says"}:
        raise PacketError("presentation accepts only does, emotion, tell, and says (legacy: feels)")
    lines = []
    for key in opening_fields:
        value = presentation.get(key, "")
        if not isinstance(value, str):
            raise PacketError(f"presentation.{key} must be text")
        value = value.strip().strip("*_ ")
        if value and value.lower() not in ("none", "n/a", "null"):
            if "\n" in value or "\r" in value:
                raise PacketError(f"presentation.{key} must be one line; the runtime owns line breaks")
            lines.append(f"*{value}*")
    says = presentation.get("says", "")
    if not isinstance(says, str):
        raise PacketError("presentation.says must be text")
    # Speech keeps its paragraph breaks; the runtime only normalizes the
    # spacing around them (CRLF, stray trailing spaces, runs of blank lines).
    says = re.sub(r"\n{3,}", "\n\n", "\n".join(
        line.rstrip() for line in says.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    )).strip()
    if says:
        if lines:
            lines.append("")
        lines.append(says)
    return "\n".join(lines)


def pressing_needs(body):
    """Classify maintenance needs into pressure bands without ordering any action."""
    needs = []
    for need, (pressing_at, acute_at) in PRESSING_NEED_BANDS.items():
        level = body[need]
        if level > pressing_at:
            band = 1 if level >= acute_at else 0
            needs.append({
                "need": need, "level": level, "band": band,
                "cue": PRESSING_NEED_CUES[need][band],
            })
    # Acute bands first, then by level: salience escalates per threshold crossed.
    needs.sort(key=lambda item: (-item["band"], -item["level"], item["need"]))
    return needs


def operator_flags(connection, now=None):
    """Surface needs that have stayed pressing too long, for the operator only."""
    config = runtime_config(connection)
    at = now
    if at is None:
        anchor = (config.get("history") or {}).get("last_event_at")
        at = golem.parse_event_time(anchor) if anchor else datetime.now(timezone.utc)
    flags = []
    for need, since in sorted((config.get("pressing_since") or {}).items()):
        hours = max(0.0, (at - golem.parse_event_time(since)).total_seconds() / 3600)
        if hours >= OPERATOR_FLAG_AFTER_HOURS:
            flags.append({"need": need, "pressing_since": since, "hours": round(hours, 2)})
    return flags


def record_need_deferrals(connection, entries):
    """Record an explicit, chosen deferral of a pressing need in the ledger."""
    config = runtime_config(connection)
    ledger = config.setdefault("need_deferrals", [])
    for entry in entries:
        ledger.append({
            "need": entry["need"], "reason": entry["reason"].strip(),
            "at": entry["at"], "event_id": entry["event_id"],
        })
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))


def validated_body_check(decision):
    """Require a signed body assertion on every decision, even when all negative.

    Omission is not silence: a missing body_check is an explicit, logged failure,
    the same fail-loud pattern as the sleep-onset and placement validators.
    """
    body_check = decision.get("body_check")
    if not isinstance(body_check, dict):
        raise PacketError('Decision requires a signed body_check: '
                         '{"ate": bool, "slept": bool, "sensation": "none"|"felt", "peaked": bool}')
    if set(body_check) != {"ate", "slept", "sensation", "peaked"}:
        raise PacketError("body_check requires exactly the ate, slept, sensation, and peaked channels")
    if type(body_check["ate"]) is not bool or type(body_check["slept"]) is not bool \
            or type(body_check["peaked"]) is not bool:
        raise PacketError("body_check ate, slept, and peaked must be booleans")
    if body_check["sensation"] not in ("none", "felt"):
        raise PacketError('body_check sensation must be "none" or "felt"')
    return body_check


# Top-level keys of the decision contract. Anything else is a misfiled channel
# and is rejected by name so a host can tell it apart from a filed one.
KNOWN_DECISION_KEYS = frozenset({
    "id", "character_id", "presentation", "reply", "action", "outcome", "focus",
    "plans", "activity", "learning", "remember", "experience", "appraisal",
    "stimulus", "body_check", "need_deferral", "dream", "notebook",
    "goal_events", "motivation_events", "dialect", "behavior",
})

_OBJECT_KEYS = ("presentation", "plans", "activity", "learning", "remember", "experience",
                "appraisal", "stimulus", "need_deferral", "dream", "notebook",
                "goal_events", "motivation_events", "behavior")
_TEXT_KEYS = ("reply", "action", "outcome", "focus", "dialect", "character_id")


def turn_schema(request):
    """Turn-specific JSON Schema for the resolve() decision, derived from the
    resolver rules in this module rather than a separate hand-maintained list.

    The schema names the pending event ID as a const, always requires
    body_check, forbids presentation.says on silent behavior_timer turns,
    requires a choice or private report on those turns, offers exactly the
    applicable pressing needs in need_deferral, and narrows activity ops when
    an activity is due. Complementary fields stay allowed; ambiguity (unknown
    keys, competing wrappers) stays rejected by the parser.
    """
    event = request.get("event") or {}
    trigger = event.get("trigger")
    # Prepared packets keep kind for idle/activity events; incoming speech is
    # identified by its text payload.
    kind = event.get("kind") or ("incoming" if event.get("text") else None)
    properties = {
        "id": {"type": "string", "const": event.get("id")},
        "body_check": {
            "type": "object", "required": ["ate", "slept", "sensation", "peaked"],
            "properties": {"ate": {"type": "boolean"}, "slept": {"type": "boolean"},
                           "sensation": {"enum": ["none", "felt"]}, "peaked": {"type": "boolean"}},
        },
    }
    for key in _OBJECT_KEYS:
        properties[key] = {"type": "object"}
    for key in _TEXT_KEYS:
        properties[key] = {"type": "string"}
    presentation = {"type": "object",
                    "properties": {"does": {"type": "string"}, "emotion": {"type": "string"},
                                   "tell": {"type": "string"}, "says": {"type": "string"}}}
    properties["presentation"] = presentation
    schema = {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Simulacra resolve() decision",
        "type": "object",
        "required": ["id", "body_check"],
        "additionalProperties": False,
        "properties": properties,
    }
    if trigger == "behavior_timer":
        # Silent beats: spoken dialogue is forbidden on autonomous turns.
        presentation["properties"].pop("says")
        report_keys = ("activity", "plans", "experience", "appraisal", "need_deferral", "dream",
                       "notebook", "remember", "learning", "goal_events", "motivation_events", "focus")
        schema["anyOf"] = [{"required": [key]} for key in ("behavior", *report_keys)]
        pressing = [item["need"] for item in request.get("pressing_needs") or []
                    if item.get("need") in PRESSING_NEED_BANDS]
        if pressing:
            properties["need_deferral"] = {
                "oneOf": [
                    {"type": "object", "required": ["need", "reason"],
                     "properties": {"need": {"enum": pressing},
                                    "reason": {"type": "string", "minLength": 1}}},
                    {"type": "array", "minItems": 1,
                     "items": {"type": "object", "required": ["need", "reason"],
                               "properties": {"need": {"enum": pressing},
                                              "reason": {"type": "string", "minLength": 1}}}},
                ],
            }
    if kind == "incoming":
        # Spoken turns may answer; a silent-beats-only turn may omit it.
        schema["anyOf"] = [{"required": ["presentation"]}, {"required": ["behavior"]},
                           {"required": ["activity"]}, {"required": ["experience"]}]
    if event.get("activity_due"):
        properties["activity"] = {
            "type": "object", "required": ["op", "id"],
            "properties": {"op": {"enum": ["complete", "interrupt", "extend", "resume"]},
                           "id": {"type": "string", "const": event.get("activity_due")}},
        }
    return schema


# Channels a missing or unusable experience.stimulus must not silently zero.
_CARRIED_BODY_CHANNELS = (
    "physical_pleasure", "sexual_pleasure", "social_comfort", "playful_stimulation",
    "visceral_comfort", "tactile_contact", "physical_pain", "emotional_distress",
    "musculoskeletal_soreness", "ocular_fatigue", "headache", "exertion", "sexual_arousal",
)


def _active_body_carry(request) -> dict[str, Any]:
    """Positive body levels already on the pending tick. Explicit zeroes are not carried."""
    snapshot = (request.get("tick") or {}).get("psychosomatic_snapshot") or {}
    body = snapshot.get("autonomic_state") or {}
    carried: dict[str, Any] = {}
    for key in _CARRIED_BODY_CHANNELS:
        value = body.get(key)
        if type(value) is int and value > 0:
            carried[key] = value
    emotions = (snapshot.get("affective_state") or {}).get("emotions") or {}
    kept = {name: intensity for name, intensity in emotions.items()
            if isinstance(name, str) and type(intensity) is int and intensity > 0}
    if kept:
        carried["emotions"] = kept
    return carried


def stabilize_incomplete_stimulus(request, experience):
    """Hold active drives when experience.stimulus is missing or a channel value is unusable.

    A well-typed partial report is an intentional observation: omitted channels keep
    the existing half-life. A missing stimulus, or a channel whose value cannot be
    read, does not clear the drive. Truly invalid shapes still fail later.
    Returns (experience, warnings). The host's original decision object is not mutated
    when this is given a shallow copy.
    """
    if not isinstance(experience, dict):
        return experience, []
    carried = _active_body_carry(request)
    if "stimulus" not in experience:
        if not carried:
            return experience, []
        names = ", ".join(sorted(key for key in carried if key != "emotions"))
        if "emotions" in carried:
            names = ", ".join(part for part in (names, "emotions") if part)
        return {**experience, "stimulus": carried}, [(
            "experience.stimulus was omitted while body channels were active; "
            f"held them with no change ({names}). body_check was not given a new sensation to apply."
        )]
    stimulus = experience.get("stimulus")
    if not isinstance(stimulus, dict):
        return experience, []
    stimulus = dict(stimulus)
    notes = []
    for key in _CARRIED_BODY_CHANNELS:
        if key not in stimulus:
            continue
        value = stimulus[key]
        if type(value) is int and 0 <= value <= 100:
            continue
        prior = carried.get(key)
        if type(prior) is int:
            stimulus[key] = prior
            notes.append(f"{key} held at {prior} (unusable value {value!r})")
        else:
            stimulus.pop(key, None)
            notes.append(f"{key} ignored (unusable value {value!r}; nothing active to hold)")
    if "emotions" in stimulus and not isinstance(stimulus["emotions"], dict):
        if carried.get("emotions"):
            stimulus["emotions"] = carried["emotions"]
            notes.append("emotions held at the pending feelings (stimulus.emotions was not an object)")
        else:
            stimulus.pop("emotions", None)
            notes.append("emotions ignored (not an object and nothing active to hold)")
    elif isinstance(stimulus.get("emotions"), dict):
        prior = carried.get("emotions") or {}
        cleaned = {}
        for name, intensity in stimulus["emotions"].items():
            if isinstance(name, str) and name.strip() and name == name.strip() and type(intensity) is int and 0 <= intensity <= 100:
                cleaned[name] = intensity
            elif name in prior:
                cleaned[name] = prior[name]
                notes.append(f"emotions.{name} held at {prior[name]} (unusable value {intensity!r})")
            else:
                notes.append(f"emotions.{name} ignored (unusable value {intensity!r})")
        if cleaned != stimulus["emotions"]:
            stimulus["emotions"] = cleaned
    if not notes:
        return experience, []
    return {**experience, "stimulus": stimulus}, [(
        "Incomplete experience.stimulus used a conservative body default (no change where a prior level existed): "
        + "; ".join(notes)
    )]


def record_body_check_stats(connection, body_check):
    """Track assertion rates per channel so a decider that asserts nothing
    through every scene is visible in the numbers instead of a surprise."""
    config = runtime_config(connection)
    stats = config.setdefault("body_check_stats",
                              {"turns": 0, "ate": 0, "slept": 0, "felt": 0, "peaked": 0, "all_quiet": 0})
    stats["turns"] += 1
    if body_check["ate"]:
        stats["ate"] += 1
    if body_check["slept"]:
        stats["slept"] += 1
    if body_check["sensation"] == "felt":
        stats["felt"] += 1
    if body_check.get("peaked"):
        stats["peaked"] += 1
    if not body_check["ate"] and not body_check["slept"] and not body_check.get("peaked") \
            and body_check["sensation"] == "none":
        stats["all_quiet"] += 1
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return stats


def record_voice_drift_stats(connection, request, decision):
    """Track rolling voice-drift advisories so operators can spot register creep in status."""
    drift = (request.get("behavior_guidance") or {}).get("voice_drift")
    has_reply = isinstance(decision.get("reply"), str) and bool(decision["reply"].strip())
    if not has_reply and not drift:
        return None
    config = runtime_config(connection)
    stats = config.setdefault("voice_drift_stats", {
        "reply_turns": 0, "drift_warnings": 0, "register_flags": 0,
    })
    if has_reply:
        stats["reply_turns"] += 1
    if isinstance(drift, dict) and drift:
        stats["drift_warnings"] += 1
        if "abstract_register_drift" in drift or "register_creep" in drift:
            stats["register_flags"] += 1
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return stats


def states_sleep_onset(decision):
    """Recognize direct actions and standalone stage directions, including in a reply."""
    for field in ("action", "outcome", "reply"):
        for line in decision.get(field, "").splitlines():
            line = line.strip()
            if field == "reply" and (len(line) < 2 or line[0] not in "*_" or line[-1] != line[0]):
                continue
            if SLEEP_ONSET.fullmatch(line.strip("*_ ")):
                return True
    return False


def character_consistency_violation(request, text, card=None):
    """Return a rule id when rendered text contradicts what the character would think, feel, or say.

    Checks the pending tick's live psychosomatic snapshot and card voice contract:
    no calm concession or essay overflow while reactive/frozen, no framework or Golem telemetry terminology on the
    page, no banned dialogue markers or formatting leaks, and no technical/clinical
    dialect bleed against the card's register. Returns None when consistent.
    """
    if not isinstance(text, str):
        raise ValueError("Rendered text must be a string")
    snapshot = request["tick"]["psychosomatic_snapshot"]
    body = snapshot.get("autonomic_state", {})
    lowered = text.casefold()
    for term in SYSTEM_TERMS:
        if term in lowered:
            return "off_page_matrix"
    if golem_voice.pressure_is_acute(body):
        spoken = golem_voice.split_reply_segments(text)["spoken"].casefold()
        for pattern in CONCESSION_PATTERNS:
            if re.search(r'(?:^|[.!?]\s+|\n)\s*["“]?' + pattern, spoken):
                return "reactive_anti_concession"
    effective_card = card if isinstance(card, dict) else request.get("identity_anchor")
    voice_issue = golem_voice.voice_consistency_violation(request, text, card=effective_card)
    if voice_issue:
        return voice_issue["code"]
    return None


def require_consistent_reply(tick, reply, *, request=None, card=None):
    ctx = {**(request or {}), "tick": tick}
    violation = character_consistency_violation(ctx, reply, card=card)
    if not violation:
        return
    if violation == "reactive_anti_concession":
        raise ValueError("Draft reply concedes under acute pressure (reactive_anti_concession). "
                         "Render the character's raw reflex, refusal, or silence instead.")
    effective_card = card if isinstance(card, dict) else ctx.get("identity_anchor")
    voice_issue = golem_voice.voice_consistency_violation(ctx, reply, card=effective_card)
    if voice_issue and voice_issue["code"] == violation:
        raise ValueError(f"{voice_issue['message']} ({violation})")
    if violation == "off_page_matrix":
        raise ValueError("Draft reply leaks framework terminology (off_page_matrix). "
                         "Keep system vocabulary out of the rendered beat.")
    raise ValueError(f"Draft reply failed voice consistency check ({violation}).")


def enqueue(connection, event, history, now, *, actor_id=None):
    if event.get("trigger") == "behavior_timer":
        raise ValueError("The behavior timer is managed by the runtime")
    if "request_id" in event:
        behavior.identifier(event["request_id"], "External request")
    if "character_id" in event:
        config = runtime_config(connection)
        owner = config.get("character_id") or cached_identity(connection)
        if event["character_id"] != owner:
            raise ValueError("Event character ID does not match the selected database")
    event_id = event.get("id")
    if not isinstance(event_id, str) or not event_id.strip() or event_id.startswith("idle:"):
        raise ValueError("Event id must be nonempty and cannot begin with idle:")
    if event_id.startswith(world.RECEIPT_PREFIX) or "world_result" in event:
        raise ValueError("World result events are created from verified host receipts")
    if event.get("kind") not in ("incoming", "plan", "world"):
        raise ValueError("Event kind must be incoming, plan, or world")
    stimulus = event.get("stimulus", {})
    if not isinstance(stimulus, dict) or {"event_at", "elapsed_ms"} & stimulus.keys():
        raise ValueError("Use the event's at field for timing, outside stimulus")
    if not isinstance(event.get("context", ""), str):
        raise ValueError("Event context must be text")
    if "host_notes" in event and not isinstance(event["host_notes"], str):
        raise ValueError("Event host_notes must be text")
    if "expectation" in event:
        topic_key(event.get("topic"))
        scores(event["expectation"])
    if "topic" in event:
        topic_key(event["topic"])
    existing = connection.execute("SELECT input FROM events WHERE id = ?", (event_id,)).fetchone()
    saved = json.loads(existing["input"]) if existing is not None else None
    # An exact replay of a pre-migration event retains its original speaker routing.
    if saved != event and actor_id is not None and event["kind"] == "incoming" and not resolve_relationship_target(event):
        event = {**event, "relationship_target": relationship_memory.validate_target(actor_id)}
    if "related_delivery_id" in event:
        if event["kind"] != "incoming" or not isinstance(event["related_delivery_id"], str):
            raise ValueError("Only an incoming response can reference a delivery")
        delivery = connection.execute("SELECT recipient, status FROM behavior_delivery WHERE id=?",
                                      (event["related_delivery_id"],)).fetchone()
        if not delivery or delivery["recipient"] != resolve_relationship_target(event) or delivery["status"] not in ("sent", "unknown"):
            raise ValueError("The response must come from the recipient of an attempted delivery")
    if "interpersonal_response" in event and (
        "related_delivery_id" not in event
        or event["interpersonal_response"] not in ("accepted", "declined", "deferred", "withdrawn")
    ):
        raise ValueError("A structured interpersonal response requires a linked delivery and a valid response")
    if existing is not None:
        if saved != event:
            raise ValueError(f"Event ID already exists with different contents: {event_id}")
        return {"id": event_id, "queued": False}
    if "expectation_context" in event:
        expectation_dimensions(event)
    if event["kind"] == "plan" and "at" not in event:
        raise ValueError("A plan requires an at timestamp")
    due = golem.parse_event_time(event["at"]) if "at" in event else now
    last = history.get("last_event_at")
    if last and due < golem.parse_event_time(last):
        raise ValueError("Event is earlier than the last processed tick")
    connection.execute(
        "INSERT INTO events (id, due, input) VALUES (?, ?, ?)",
        (event_id, due.timestamp(), json.dumps(event)),
    )
    if event["kind"] == "incoming":
        # A user message always outranks a behavior_timer that was already
        # prepared: demote the timer to queued so the next wake answers the
        # user first. Its prepared request is dropped; re-selection
        # re-prepares it with a fresh tick. A pending idle turn is demoted
        # the same way — an idle event carries no trigger field, so the
        # behavior_timer-only clause would miss it.
        connection.execute(
            "UPDATE events SET status='queued', request=NULL "
            "WHERE status='pending' AND (json_extract(input,'$.trigger')='behavior_timer' "
            "OR json_extract(input,'$.kind')='idle')",
        )
    # Any queued event means the character is engaged: push the idle clock
    # forward so a due idle does not fire mid-conversation on the next wake.
    config = runtime_config(connection)
    config["idle_at"] = (now + timedelta(seconds=config["idle_seconds"])).timestamp()
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"id": event_id, "queued": True}


def recent_events(connection, limit=RECENT_LIMIT, since_timestamp=None):
    query = """SELECT input, due, decision, status, json_extract(request, '$.assessment') AS assessment,
                  json_extract(request, '$.body_response') AS body_response,
                  json_extract(request, '$.behavior_resolution') AS behavior_resolution FROM events
           WHERE status IN ('resolved', 'failed')"""
    params: list[Any] = []
    if since_timestamp is not None:
        query += " AND due >= ?"
        params.append(since_timestamp)
    query += " ORDER BY due DESC, rowid DESC LIMIT ?"
    params.append(limit)
    rows = connection.execute(query, params).fetchall()
    return [
        {
            "event": json.loads(row["input"]), "at": datetime.fromtimestamp(row["due"], timezone.utc).isoformat(),
            "decision": json.loads(row["decision"]), "status": row["status"],
            **({"assessment": json.loads(row["assessment"])} if row["assessment"] else {}),
            **({"body_response": json.loads(row["body_response"])} if row["body_response"] else {}),
            **({"behavior_resolution": json.loads(row["behavior_resolution"])} if row["behavior_resolution"] else {}),
        }
        for row in reversed(rows)
    ]


def body_tick(config, stimulus, event=None, connection=None, *, relationship_target=None, sensory_source="world_event"):
    state, card, durable = load_cached_character(config, connection)
    effective_stimulus = dict(stimulus)
    if (config["history"].get("activity") == "sleeping"
            and effective_stimulus.get("activity", "sleeping") != "sleeping"):
        mood = config.get("sleep_dream", {}).get("mood")
        if mood and isinstance(effective_stimulus.get("emotions", {}), dict):
            effective_stimulus["emotions"] = {**mood, **effective_stimulus.get("emotions", {})}
    rel_target = relationship_target or resolve_relationship_target(event, effective_stimulus)
    if rel_target:
        effective_stimulus["caller_or_target"] = rel_target
        if connection is not None:
            baselines = state.get("relational_baselines") or {}
            authored = baselines.get(rel_target)
            bond = dict(authored) if isinstance(authored, dict) else {}
            relation = relationship_memory.state_at(connection, rel_target, stimulus.get("event_at"), baselines)
            values = relation["values"]
            for key in ("emotional_safety", "attraction_physical", "attraction_emotional",
                        "respect_competence", "resentment_friction"):
                if key in values:
                    bond[key] = values[key]
            if "emotional_safety" not in bond:
                bond["emotional_safety"] = relationship_memory.safety_of(values)
            # Hydrated state can be shared by two databases initialized from the same card.
            state = {**state, "relational_baselines": {**baselines, rel_target: bond},
                     "relationship_state": {**relation, "target": rel_target}}
    if event is not None and connection is None:
        cues = extract_memory_cues(event, effective_stimulus, state.get("memories", {}))
        if cues:
            effective_stimulus["memory_cues"] = cues
    # The persistent loop ranks YAML and SQLite memories together after the body tick.
    body_state = {**state, "memories": {}} if connection is not None else state
    tick = golem.run_golem(body_state, effective_stimulus, history=config["history"], sensory_source=sensory_source)
    return tick, card, durable, state


def apply_appraisal(connection, request, appraisal, experience=None, *, decision=None):
    event = request["event"]
    config = runtime_config(connection)
    # Appraise at the same instant, retaining the scene without replaying one-time effects.
    stimulus = dict(event.get("stimulus", {}))
    for field in ("food_intake", "conversation", "memory_cues", "sexual_arousal", "urge", "emotions",
                  "physical_pleasure", "sexual_pleasure", "tactile_contact", "senses"):
        stimulus.pop(field, None)
    stimulus.update(event_label=event["id"], event_at=request["at"], appraisal=appraisal)
    if isinstance(experience, dict):
        observed_stimulus = experience.get("stimulus", {})
        if not isinstance(observed_stimulus, dict):
            raise ValueError("Experience stimulus must be an object")
        if {"event_at", "elapsed_ms"} & observed_stimulus.keys():
            raise ValueError("Experience stimulus cannot override event timing")
        stimulus.update(observed_stimulus)
    if isinstance(experience, dict) and "food_intake" in experience:
        stimulus["food_intake"] = experience["food_intake"]
    stimulus["event_label"] = event["id"]
    prior_sequence = config["history"].get("event_sequence")
    prior_cues = config["history"].get("recent_cues")
    target = resolve_relationship_target(event) or resolve_relationship_target(event, stimulus)
    after, card, durable, state = body_tick(config, stimulus, connection=connection, relationship_target=target,
                                           sensory_source="character_report")
    if after["golem_meta"].get("attention_capture"):
        request["attention_after_body_tick"] = after["golem_meta"]["attention_capture"]
    if decision and "reply" in decision:
        require_consistent_reply(after, decision["reply"], request=request, card=card)
    # The event's initial tick has already advanced persisted history. Apply
    # post-tick bodily consequences (such as eating) at the same instant without
    # double-counting the event sequence or somatic cue history.
    next_history = after["next_history"]
    if prior_sequence is not None:
        next_history["event_sequence"] = prior_sequence
    if prior_cues is not None:
        next_history["recent_cues"] = prior_cues
    newly_noticed = after["golem_meta"].get("sensory_memory_cues", [])
    deliberate_cues = sorted(golem.cue_keys(stimulus.get("memory_cues", [])))[:8]
    if newly_noticed or deliberate_cues:
        next_history["pending_memory_recall"] = {
            "at": request["at"], "sensory_cues": newly_noticed, "deliberate_cues": deliberate_cues,
        }
    if newly_noticed:
        request["sensory_memory_cues"] = list(dict.fromkeys([
            *request.get("sensory_memory_cues", []), *newly_noticed,
        ]))
    config["history"] = next_history
    before = request["tick"]

    def measurements(tick):
        body = tick["psychosomatic_snapshot"]["autonomic_state"]
        fields = ("stress", "arousal", "sexual_drive", "sexual_excitation", "sexual_inhibition", "sexual_arousal",
                  "physical_pleasure", "sexual_pleasure", "orgasm", "orgasm_recovery", "fatigue",
                  "somatic_telemetry", "endocrine_state")
        return {**{key: body[key] for key in fields if key in body},
                **{key: tick["golem_meta"][key] for key in ("senses", "flavor") if key in tick.get("golem_meta", {})},
                "somatic_map": body.get("somatic_map", {}),
                "emotions": tick["psychosomatic_snapshot"]["affective_state"].get("emotions", {}),
                "interest": tick["next_history"]["appraisal_effects"]["interest"]}

    initial, final = measurements(before), measurements(after)
    request["physical_intensity"] = max(request.get("physical_intensity", 0), recall.physical_intensity(final))
    request["body_response"] = {"before": initial, "after": final}
    if experience is not None and ("benefit" in experience or "cost" in experience):
        observed = scores(experience)
        pursuit = request.get("initiative_result")
        pursuit_topic = initiative.assessment_topic(pursuit) if pursuit else None
        expected_topic = pursuit_topic or event.get("topic")
        topic = topic_key(experience.get("topic", expected_topic))
        assessing_pursuit = pursuit is not None and topic == pursuit_topic
        if event.get("topic") and not assessing_pursuit and topic != topic_key(event["topic"]):
            raise ValueError("Experience must refer to the event topic")
        if assessing_pursuit and not request.get("initiative_result_confirmed"):
            raise PacketError("The outcome is unconfirmed. Wait for an observed result before appraising it.")
        estimates = config.setdefault("expectations", {})
        dimensions = initiative.dimensions(pursuit) if assessing_pursuit else expectation_dimensions(event, experience)
        if target:
            dimensions["relationship"] = {**state["relationship_state"]["values"], "target": target}
        chosen_forecast = (pursuit.get("expected") or {}) if assessing_pursuit else {}
        forecast = chosen_forecast or event.get("expectation") or request.get("situational_expectations", {}).get(topic)
        if forecast is None:
            forecast = contextual_forecast(config, topic, dimensions, request["at"])
        # Preserve legacy topic aggregates as broad fallbacks, while learning
        # situation-specific evidence independently from current relationship cues.
        prior = estimates.get(topic) if assessing_pursuit else estimates.get(topic, forecast)
        estimates[topic] = next_expectation(prior, observed)
        contextual = record_contextual_expectation(config, topic, dimensions, observed, request["at"])
        activity_data = (request.get("activity") or {}).get("data", {}) if event.get("activity_due") else {}
        decision = decision or {}
        comparison = {
            "planned_action": activity_data.get("action") or event.get("context"),
            "expected_outcome": activity_data.get("expected_outcome"),
            "action": decision.get("action"),
            "outcome": decision.get("outcome"),
        }
        request["assessment"] = {
            "dimensions": dimensions,
            **{key: value for key, value in comparison.items() if value},
            **({"forecast_error": {key: round(observed[key] - forecast[key], 2) for key in observed}}
               if forecast is not None else {}),
            **({"contextual_expectation": contextual} if contextual is not None else {}),
            "topic": topic, "forecast": forecast, "observed": observed, "before": initial, "after": final,
            "evidence": observed, "next_expectation": estimates[topic],
        }
    if isinstance(experience, dict) and "relationship_change" in experience:
        relationship_memory.apply_change(
            connection, experience["relationship_change"], request["at"],
            (durable or {}).get("relational_baselines") or {},
            speaker=resolve_relationship_target(event) if event["kind"] == "incoming" else None,
        )
    connection.execute("UPDATE runtime SET data = ? WHERE id = 1", (json.dumps(config),))
    connection.execute("UPDATE events SET request = ? WHERE id = ?", (json.dumps(request), event["id"]))
    return request["body_response"]


def copied_card_field(card, reply):
    """Return the first descriptive field sharing eight consecutive words with a rendered reply."""
    if not isinstance(reply, str):
        raise ValueError("Character reply must be text")

    def phrases(text):
        words = re.findall(r"[^\W_]+", text.casefold())
        return {tuple(words[i:i + 8]) for i in range(len(words) - 7)}

    def descriptions(value, path):
        if isinstance(value, str):
            yield path, value
        elif isinstance(value, dict):
            for key, child in value.items():
                if key != "signature_tics":
                    yield from descriptions(child, f"{path}.{key}")
        elif isinstance(value, list):
            for index, child in enumerate(value):
                yield from descriptions(child, f"{path}[{index}]")

    spoken = phrases(reply)
    if spoken:
        for field in ("physical", "voice", "voice_archetype", "default_somatic_alignment",
                      "cognitive_bias", "cognitive_gift", "goals", "motivations", "incentives",
                      "cultural_bias", "history_anchors", "relationships", "depth_of_knowledge",
                      "pleasure_sources", "physical_pleasure_sources", "sexual_pleasure_sources"):
            for path, description in descriptions(card.get(field), field):
                if spoken.intersection(phrases(description)):
                    return path
    return None


def resolve(connection, decision, history, now):
    config = runtime_config(connection)
    owner = config.get("character_id")
    if owner is not None and decision.get("character_id") != owner:
        raise ValueError("Decision must include the pending character_id")
    if owner is None and "character_id" in decision:
        if decision["character_id"] != cached_identity(connection):
            raise ValueError("Decision belongs to a different character")
    event_id = decision.get("id")
    if not isinstance(event_id, str):
        raise ValueError("Decision requires an event id")
    if "presentation" in decision:
        rendered = render_presentation(decision["presentation"])
        if "reply" in decision:
            raise PacketError("Return presentation or legacy reply, not both")
        if rendered:
            decision = {**decision, "reply": rendered}
    if any(not isinstance(decision.get(key, ""), str) for key in ("action", "outcome")):
        raise PacketError("Decision action and outcome must be text")
    if decision.get("focus") is not None and not isinstance(decision["focus"], str):
        raise PacketError("Supply one focus ID or null")
    if "reply" in decision:
        if not isinstance(decision["reply"], str):
            raise PacketError("Character reply must be text")
        if not decision["reply"].strip():
            decision = {key: value for key, value in decision.items() if key != "reply"}
    plans = decision.get("plans", [])
    if not isinstance(plans, list) or any(not isinstance(plan, dict) for plan in plans):
        raise PacketError("Decision plans must be an array of event objects")
    if "activity" in decision and not isinstance(decision["activity"], dict):
        raise PacketError("Decision activity must be an object")
    learning = decision.get("learning")
    if "learning" in decision:
        if not isinstance(learning, dict):
            raise PacketError("Decision learning must be an object")
        topic_key(learning.get("topic"))
        observation = learning.get("observation")
        if not isinstance(observation, str) or not observation.strip():
            raise PacketError("Decision learning requires an observation")
        sources = learning.get("sources", [])
        if not isinstance(sources, list) or any(not isinstance(source, str) for source in sources):
            raise PacketError("Learning sources must be an array of text references")
    remember_entries = []
    if "remember" in decision:
        raw_rem = decision["remember"]
        if isinstance(raw_rem, dict):
            raw_list = [raw_rem]
        elif isinstance(raw_rem, list) and all(isinstance(item, dict) for item in raw_rem):
            raw_list = raw_rem
        else:
            raise PacketError("Decision remember must be a memory object or list of memory objects")
        remember_valid = {"id", "kind", "summary", "reason", "cues", "at",
                          "emotional_intensity", "physical_intensity", "remember_by_choice"}
        remember_aliases = {"text": "summary", "content": "summary", "note": "summary",
                            "memory": "summary", "cue": "cues", "tag": "cues", "tags": "cues",
                            "keywords": "cues", "type": "kind", "memory_id": "id", "why": "reason"}
        for idx, item in enumerate(raw_list):
            # Tolerant structural repair (mirrors the Rust host): aliases mapped,
            # unknown keys dropped; semantics validated strictly below.
            item = goal_evolution._repair_event_entry(item, remember_valid, remember_aliases)
            mem_id = item.get("id") or (f"mem:{event_id}" if len(raw_list) == 1 else f"mem:{event_id}:{idx + 1}")
            kind = (item.get("kind") or "detailed").strip() if isinstance(item.get("kind", "detailed"), str) else ""
            summary = item.get("summary")
            reason = item.get("reason") or "Saved during turn"
            if not isinstance(mem_id, str) or not mem_id.strip():
                raise PacketError("Remembered memory id must be nonempty text")
            if mem_id.strip().startswith("dream:"):
                raise PacketError("The dream: memory ID prefix is reserved for waking recall")
            if kind not in ("detailed", "footnote", "dream"):
                raise PacketError("Remembered memory kind must be detailed, footnote, or dream")
            if not isinstance(summary, str) or not summary.strip():
                raise PacketError("Remembered memory requires a nonempty summary")
            if not isinstance(reason, str) or not reason.strip():
                raise PacketError("Remembered memory reason must be nonempty text")
            cues = sorted(golem.cue_keys(item.get("cues")))
            if not cues:
                raise PacketError("Remembered memory requires at least one recall cue")
            remember_entries.append({
                **recall.retention_fields(item),
                "id": mem_id.strip(),
                "kind": kind,
                "summary": summary.strip(),
                "reason": reason.strip(),
                "cues": cues,
            })
    row = connection.execute("SELECT status, decision, request FROM events WHERE id = ?", (event_id,)).fetchone()
    if row and row["status"] == "resolved":
        accepted = json.loads(row["decision"])
        if isinstance(accepted.get("reply"), str) and not accepted["reply"].strip():
            accepted.pop("reply")
        if owner:
            accepted.setdefault("character_id", owner)  # Pre-profile delivery retry.
        if accepted == decision:
            receipt = db_mod.completed_event(connection, event_id)
            return {"id": event_id, "resolved": False, **(
                {"next_wake_at": receipt["next_wake_at"]} if "next_wake_at" in receipt else {}
            )}
    if not row or row["status"] != "pending":
        raise ValueError("Decision must refer to the pending event")
    top_level_stimulus = decision.get("stimulus")
    misplaced = BODY_STIMULUS_FIELDS & decision.keys()
    if isinstance(top_level_stimulus, dict):
        misplaced |= (BODY_STIMULUS_FIELDS | {"activity"}) & top_level_stimulus.keys()
    raw_experience = decision.get("experience", {})
    if isinstance(raw_experience, dict):
        misplaced |= ((BODY_STIMULUS_FIELDS - {"food_intake"}) | {"activity"}) & raw_experience.keys()
    if misplaced:
        paths = ", ".join(f"experience.stimulus.{key}" for key in sorted(misplaced))
        raise PacketError(f"Move misplaced stimulus fields to {paths}")
    unknown_keys = sorted(key for key in decision if key not in KNOWN_DECISION_KEYS)
    if unknown_keys:
        raise PacketError(
            f"Unknown top-level decision key(s): {', '.join(unknown_keys)}. "
            "Use the contract channels (e.g. experience.relationship_change, goal_events, "
            "experience.stimulus.*) instead of misfiled top-level names.")
    request = json.loads(row["request"])
    choice = behavior.validate_choice(decision, request)
    pursuit = initiative.selected(request, choice, decision)
    if request["event"].get("trigger") == "behavior_timer" and choice is None:
        has_report = any(decision.get(key, "").strip() for key in ("action", "outcome")) or any(
            decision.get(key) for key in (
                "activity", "plans", "experience", "appraisal", "need_deferral", "dream", "notebook",
                "remember", "learning", "goal_events", "motivation_events",
            )
        )
        if not has_report and "focus" not in decision:
            raise PacketError("An autonomous turn needs behavior.choice or a private report of what happened. "
                              "Use behavior.choice=inactive if the character chose to do nothing.")
    resolution = None
    if choice is not None:
        resolution = world.select(config, request, decision) or behavior.record_choice(
            connection, config, request, choice, resolve_relationship_target(request["event"]), now)
        if pursuit:
            resolution["initiative"] = pursuit
        request["behavior_resolution"] = resolution
    original_decision = decision
    if resolution and resolution["status"] in ("blocked", "unavailable"):
        residue.record_rejection(connection, event_id, "behavior_gate", resolution["status"],
                                 f"choice={choice.get('id', '') if choice else ''}")
        # Keep the attempted choice in the ledger. Its claimed consequences
        # cannot change the body or persist as accomplished work.
        decision = {key: value for key, value in decision.items() if key not in (
            "action", "outcome", "activity", "experience", "appraisal", "goal_events", "motivation_events",
            "learning", "remember", "dream", "notebook", "reply",
            "presentation",
        )}
        decision["body_check"] = {"ate": False, "slept": False, "sensation": "none",
                                 "peaked": bool(request["tick"]["psychosomatic_snapshot"]["autonomic_state"].get("orgasm"))}
        raw_experience = {}
        remember_entries = []
        learning = None
    if request["event"].get("trigger") == "behavior_timer" and "reply" in decision:
        raise PacketError("Use behavior contact to send an autonomous message")
    draft_reply = decision.get("reply")
    if resolution and resolution["status"] == "pending":
        draft_reply = choice["message"]
        contact_stimulus = raw_experience.get("stimulus", {}) if isinstance(raw_experience, dict) else None
        if ({"action", "activity", "outcome"} & decision.keys() or not isinstance(raw_experience, dict)
                or raw_experience.keys() - {"appraisal", "stimulus"} or not isinstance(contact_stimulus, dict)
                or contact_stimulus.keys() - {"emotions"}):
            raise PacketError("Resolve the contact outcome after the host reports delivery or a response")
    card = None
    if draft_reply is not None or "dialect" in decision:
        _, card, _ = load_cached_character(config, connection)
    if draft_reply is not None:
        field = copied_card_field(card, draft_reply)
        if field:
            raise PacketError(f"Draft reply copies card field {field}. Render this beat in the character's own words.")
    result = {"id": event_id, "resolved": True}
    activity_transition = None
    activity = decision.get("activity")
    due_sleep = False
    if request["event"].get("activity_due"):
        due = connection.execute(
            "SELECT id, state FROM activities WHERE due_event_id=? AND status='due'", (event_id,)
        ).fetchone()
        if due:
            due_sleep = due["state"] == "sleeping"
            if activity is None and due_sleep:
                activity = {"op": "complete", "id": due["id"]}
            if not activity or activity.get("id") != due["id"] or activity.get("op") not in (
                "complete", "extend", "interrupt"
            ):
                raise PacketError("A due activity decision must complete, extend, or interrupt that activity")
    observed_activity = request["event"].get("stimulus", {}).get("activity")
    if activity is None and observed_activity in ("awake", "resting"):
        sleep = active_activity(connection)
        if sleep and sleep["state"] == "sleeping":
            activity = {"op": "interrupt", "id": sleep["id"], "state": observed_activity}
    if activity is not None:
        if activity.get("op") == "start" and decision.get("action") and isinstance(activity.get("data", {}), dict):
            activity = {**activity, "data": {"action": decision["action"], **activity.get("data", {})}}
        if (activity.get("op") == "start" and activity.get("kind") == "reading"
                and (config.get("reading") or {}).get("books")
                and reading.book_for_activity(config, activity) is None):
            raise PacketError(
                "Reading activity data.book must name a book on the reading shelf (by id or title); "
                "the shelf has no such book, so no passage could ever be served")
        activity_transition = apply_activity_decision(connection, activity, event_id, request["at"])
        if (request.get("initiative_result") and request["event"].get("activity_due")
                and activity_transition["op"] in ("complete", "interrupt")):
            request["initiative_result_confirmed"] = True
    if (config["history"].get("activity") != "sleeping" and is_tuck_in(request["event"])
            and states_sleep_onset(decision)
            and (activity_transition or {}).get("state") != "sleeping"):
        raise PacketError("If the character falls asleep, include a timed sleeping activity in the decision")
    # Cross-checks compare structured fields against structured records only;
    # the host never grades her feelings, only the paperwork and its contradictions.
    experience_fields = decision.get("experience") if isinstance(decision.get("experience"), dict) else {}
    observed_fields = experience_fields.get("stimulus") if isinstance(experience_fields.get("stimulus"), dict) else {}
    scheduled_intake = "food_intake" in ((activity_transition or {}).get("effects") or {})
    meal_recorded = scheduled_intake or "food_intake" in experience_fields or "food_intake" in observed_fields
    slept_during_tick = request["tick"]["next_history"].get("activity") == "sleeping"
    completed_bodily_activity = (
        request["event"].get("activity_due") and (activity_transition or {}).get("op") == "complete"
        and (scheduled_intake or due_sleep)
    )
    if ("body_check" not in decision and completed_bodily_activity
            and not ("food_intake" in experience_fields or BODY_STIMULUS_FIELDS & observed_fields.keys())):
        body_check = {"ate": scheduled_intake, "slept": slept_during_tick, "sensation": "none",
                      "peaked": bool(request["tick"]["psychosomatic_snapshot"]["autonomic_state"].get("orgasm"))}
    else:
        body_check = validated_body_check(decision)
    if meal_recorded and body_check["ate"] is False:
        raise PacketError("Food intake is recorded this turn; body_check.ate contradicts the record")
    if body_check["ate"] is True and not meal_recorded:
        raise PacketError("body_check.ate is asserted without food intake this turn")
    sleeping_now = (activity_transition or {}).get("state") == "sleeping" or slept_during_tick
    if body_check["slept"] and not sleeping_now:
        raise PacketError("body_check.slept is asserted without a sleeping activity this turn")
    if body_check["sensation"] == "felt" and not (BODY_STIMULUS_FIELDS & observed_fields.keys()):
        raise PacketError('body_check.sensation is "felt" without a bodily field in experience.stimulus')
    # Verification contract (documented per finish-list item 8):
    # - ate=False with recorded food: rejected (above)
    # - ate=True without food: rejected (above)
    # - slept=True without sleeping activity: rejected (above)
    # - sensation="felt" without bodily stimulus: rejected (above)
    # - slept=False during sleep and sensation="none" with bodily stimulus are
    #   NOT rejected: the host may legitimately override these, and the body
    #   tick already integrates stimulus independently of the assertion.
    # - peaked is checked after the body response is final (below), both ways
    #   against the turn's recorded peak, so words and body cannot drift apart.
    pressing = request.get("pressing_needs") or []
    if pressing and request["event"].get("kind") == "idle":
        deferral = decision.get("need_deferral")
        if isinstance(deferral, dict):
            deferrals = [deferral]
        elif isinstance(deferral, list) and all(isinstance(item, dict) for item in deferral):
            deferrals = deferral
        else:
            deferrals = []
        need_aliases = {"sleep": "sleep_debt", "sleepy": "sleep_debt", "tired": "fatigue",
                        "exhausted": "fatigue", "weary": "fatigue", "hungry": "hunger",
                        "starving": "hunger"}
        for item in deferrals:
            # Tolerant structural repair (mirrors the Rust host): a supplied
            # need-name alias maps onto the contract name; reason aliases map
            # onto reason; unknown keys drop. Semantics stay strict below.
            if isinstance(item.get("need"), str):
                low = item["need"].strip().lower()
                if low not in PRESSING_NEED_BANDS and low in need_aliases:
                    item["need"] = need_aliases[low]
            for alias in ("why", "note", "notes", "comment", "comments"):
                if alias in item and "reason" not in item:
                    item["reason"] = item.pop(alias)
                else:
                    item.pop(alias, None)
            if (not isinstance(item.get("need"), str) or item["need"].strip() not in PRESSING_NEED_BANDS
                    or not isinstance(item.get("reason"), str) or not item["reason"].strip()):
                raise PacketError("A need deferral requires a pressing need and a nonempty reason")
        addressed = set()
        if activity_transition:
            state = activity_transition.get("state")
            if state == "sleeping":
                addressed.update(("sleep_debt", "fatigue"))
            elif state == "resting":
                addressed.add("fatigue")
        # An ongoing sleep/rest activity (not interrupted or completed by this
        # decision) already addresses sleep_debt/fatigue, mirroring the
        # ongoing-meal rule for hunger below.
        ongoing_activity = active_activity(connection) or {}
        if ongoing_activity.get("state") == "sleeping":
            addressed.update(("sleep_debt", "fatigue"))
        elif ongoing_activity.get("state") == "resting":
            addressed.add("fatigue")
        intake = experience_fields.get("food_intake", observed_fields.get("food_intake"))
        if any(item["need"] == "hunger" for item in pressing):
            ongoing = (active_activity(connection) if activity_transition else request.get("activity")) or {}
            planned_intake = (ongoing.get("data", {}).get("effects") or {}).get("food_intake", 0)
            completed_intake = ((activity_transition or {}).get("effects") or {}).get("food_intake", 0)
            if any(type(value) is int and value > 0 for value in (intake, planned_intake, completed_intake)):
                addressed.add("hunger")
        deferred = {item["need"].strip() for item in deferrals}
        unmet = [item["need"] for item in pressing
                 if item["need"] not in addressed and item["need"] not in deferred]
        if unmet:
            raise PacketError(
                f"Pressing need(s) {', '.join(unmet)} on an idle turn require an addressing activity "
                "or an explicit need_deferral with a reason; the choice stays hers"
            )
        if deferred:
            record_need_deferrals(connection, [
                {"need": item["need"].strip(), "reason": item["reason"],
                 "at": request["at"], "event_id": event_id}
                for item in deferrals if item["need"].strip() in {entry["need"] for entry in pressing}
            ])
            config = runtime_config(connection)
    if "experience" in decision or "appraisal" in decision or activity_transition:
        if not isinstance(raw_experience, dict):
            raise PacketError("Experience must be an object")
        experience = dict(raw_experience)
        experience, feedback_warnings = stabilize_incomplete_stimulus(request, experience)
        if feedback_warnings:
            result["body_feedback_warnings"] = feedback_warnings
        stimulus_effects = experience.get("stimulus", {})
        if not isinstance(stimulus_effects, dict):
            raise PacketError("Experience stimulus must be an object")
        thermal = stimulus_effects.get("thermal_contact")
        if thermal is not None and (type(thermal) is not int or not -100 <= thermal <= 100):
            result.setdefault("body_feedback_warnings", []).append(
                f"thermal_contact ignored: must be an integer delta from -100 to 100, got {thermal!r}")
        observed_activity = stimulus_effects.get("activity")
        if activity_transition is None and observed_activity in ("awake", "resting"):
            sleep = active_activity(connection)
            if sleep and sleep["state"] == "sleeping":
                activity_transition = apply_activity_decision(
                    connection, {"op": "interrupt", "id": sleep["id"], "state": observed_activity},
                    event_id, request["at"],
                )
        if activity_transition and activity_transition["op"] == "start":
            if "food_intake" in experience or "food_intake" in stimulus_effects:
                raise PacketError("Duration activity effects apply at completion, not at start")
        if activity_transition:
            experience["stimulus"] = {**experience.get("stimulus", {}),
                                       "activity": activity_transition["state"]}
            experience.update(activity_transition.get("effects", {}))
        if "appraisal" in decision and "appraisal" in experience:
            raise PacketError("Supply the turn appraisal once")
        if "food_intake" in experience and (
            type(experience["food_intake"]) is not int or not 0 <= experience["food_intake"] <= 100
        ):
            raise PacketError("Food intake must be an integer score from 0 to 100")
        appraisal = decision.get("appraisal", experience.get("appraisal", {}))
        draft = {**decision, "reply": draft_reply} if draft_reply is not None else decision
        result["body_response"] = apply_appraisal(
            connection, request, appraisal, experience, decision=draft,
        )
    elif draft_reply is not None:
        require_consistent_reply(request["tick"], draft_reply, request=request, card=card)
    # The body response is now final (the prepare tick's response, updated by this
    # decision's own stimulus). peaked is checked both ways against the turn's
    # recorded peak so the signed assertion and the body cannot drift apart.
    final_body = (result.get("body_response") or request.get("body_response") or {}).get("after") or {}
    peaked_recorded = bool(final_body.get("orgasm"))
    if body_check["peaked"] and not peaked_recorded:
        raise PacketError("body_check.peaked is asserted without a recorded peak this turn")
    if peaked_recorded and not body_check["peaked"]:
        raise PacketError("A peak is recorded this turn; body_check.peaked contradicts the record")
    if {"goal_events", "motivation_events", "dialect"} & decision.keys():
        config = runtime_config(connection)
        if "goal_events" in decision:
            goal_evolution.record_goal_events(config, request, decision["goal_events"])
        if "motivation_events" in decision:
            goal_evolution.record_motivation_events(config, request, decision["motivation_events"])
        if "dialect" in decision:
            dialect = decision["dialect"]
            if dialect is not None and (not isinstance(dialect, str) or not dialect.strip()):
                raise PacketError("Decision dialect must be descriptive text or null")
            clean_dialect = dialect.strip() if dialect is not None else None
            golem_voice.validate_dialect_choice(clean_dialect, card)
            config["dialect"] = clean_dialect
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    if ("dream" in decision or history.get("activity") == "sleeping"
            or "sleep_dream" in config or "waking_dream" in config):
        # Appraisal may just have completed or interrupted a sleep activity.
        config = runtime_config(connection)
        dreams.finish_turn(config, request, decision, remember_entries)
        connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    for plan in plans:
        follow_up = {**plan, "kind": "plan"}
        if "context" not in follow_up and request["event"]["kind"] in ("idle", "plan"):
            context = decision.get("outcome") or decision.get("action")
            if context:
                follow_up["context"] = context
        enqueue(connection, follow_up, history, now)
    if learning:
        connection.execute(
            "INSERT INTO observations VALUES (?, ?, ?)",
            (event_id, topic_key(learning["topic"]), json.dumps(learning)),
        )
    if (isinstance(request.get("reading"), dict) and "chunk_index" in request["reading"]
            and focus.reading_has_attention(request, decision)):
        reading.advance_progress(connection, runtime_config(connection), request, now)
    if "notebook" in decision:
        page = recall.use_notebook(connection, decision["notebook"], event_id, request["at"])
        if page is not None:
            config = runtime_config(connection)
            config["notebook_page"] = page
            result["notebook_page"] = page
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    if remember_entries:
        ensure_activity_schema(connection)
        created_at = request["at"]
        affect = request["tick"]["psychosomatic_snapshot"]["affective_state"]
        emotions = result.get("body_response", {}).get("after", {}).get("emotions", affect.get("emotions", {}))
        new_entries = []
        for entry in remember_entries:
            existing = connection.execute(
                "SELECT kind, summary, reason, cues FROM memories WHERE id=?", (entry["id"],),
            ).fetchone()
            if existing:
                same_memory = all(existing[key] == entry[key] for key in ("kind", "summary", "reason"))
                if not same_memory or sorted(golem.cue_keys(json.loads(existing["cues"]))) != entry["cues"]:
                    raise PacketError(f"Memory ID already exists: {entry['id']}")
                continue
            connection.execute(
                """INSERT INTO memories (id, kind, summary, reason, cues, created_at, event_id)
                   VALUES (?, ?, ?, ?, ?, ?, ?)""",
                (entry["id"], entry["kind"], entry["summary"], entry["reason"],
                 json.dumps(entry["cues"]), created_at, event_id),
            )
            entry.setdefault("emotional_intensity", max(affect.get("emotional_intensity", 0), max(emotions.values(), default=0)))
            body = request["tick"]["psychosomatic_snapshot"]["autonomic_state"]
            after_body = result.get("body_response", {}).get("after", {})
            entry.setdefault("physical_intensity", max(recall.physical_intensity(body), recall.physical_intensity(after_body)))
            entry["at"] = created_at
            recall.index_entry(connection, entry, "stored", datetime.fromisoformat(created_at).timestamp())
            new_entries.append(entry)
        if new_entries:
            # Committed memories are queued and published into the database
            # durable state by flush_memory_log after the transaction.
            connection.executemany(
                "INSERT OR IGNORE INTO memory_log_queue (id, entry) VALUES (?, ?)",
                [(entry["id"], json.dumps(entry)) for entry in new_entries],
            )
        if new_entries:
            result["remembered"] = [entry["id"] for entry in new_entries]
    result["body_check_stats"] = record_body_check_stats(connection, body_check)
    # A pending contact message belongs to the delivery queue alone. Putting
    # it in the result too would let a host dispatch it twice.
    if draft_reply is not None and not (resolution and resolution["status"] == "pending"):
        result["reply"] = draft_reply
    voice_stats = record_voice_drift_stats(connection, request, decision)
    if voice_stats is not None:
        result["voice_drift_stats"] = voice_stats
    if resolution:
        if resolution["status"] == "selected":
            op = (activity_transition or {}).get("op")
            if op in ("start", "resume", "extend"):
                resolution["status"] = "ongoing"
            elif op == "complete" or decision.get("outcome"):
                resolution["status"] = "completed"
        result["behavior_status"] = resolution["status"]
        if resolution["status"] == "inactive" and request["event"].get("trigger") == "behavior_timer":
            queued = connection.execute("SELECT min(due) FROM events WHERE status='queued'").fetchone()[0]
            timer = config.get("behavior_due_at", config["idle_at"])
            due = min(timer, queued) if queued is not None else timer
            resolution["next_wake_at"] = datetime.fromtimestamp(due, timezone.utc).isoformat()
            result["next_wake_at"] = resolution["next_wake_at"]
        if resolution["status"] == "tool_pending":
            world.queue(connection, runtime_config(connection), event_id)
        connection.execute("UPDATE events SET request=? WHERE id=?", (json.dumps(request), event_id))
    if ("focus" in decision or "attention_after_body_tick" in request or request.get("attention", {}).get("current")):
        live_config = runtime_config(connection)
        if focus.resolve(live_config, request, decision, active_activity(connection)):
            request["focus_after"] = live_config.get("foreground_focus")
            connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(live_config),))
            connection.execute("UPDATE events SET request=? WHERE id=?", (json.dumps(request), event_id))
    if request["event"]["kind"] != "idle" or request.get("sensory_memory_cues"):
        ensure_episode_index(connection)
        index_episode(connection, request["event"], decision, request.get("sensory_memory_cues", ()))
    connection.execute(
        "UPDATE events SET status = 'resolved', decision = ? WHERE id = ?",
        (json.dumps(original_decision), event_id),
    )
    residue.record_decision(
        connection, request, original_decision,
        blocked=bool(resolution and resolution["status"] in ("blocked", "unavailable")),
    )
    operator_queue.record_success(connection, event_id)
    return result


def has_unparked_pending(connection):
    """True when a pending event is not parked by the operator queue."""
    for row in connection.execute("SELECT id FROM events WHERE status = 'pending'").fetchall():
        if not operator_queue.is_parked(connection, row["id"]):
            return True
    return False


def next_queued_event(connection, now):
    return connection.execute(
        """SELECT * FROM events WHERE status = 'queued' AND due <= ?
           ORDER BY due, CASE WHEN json_extract(input, '$.kind') = 'incoming' THEN 0 ELSE 1 END, rowid LIMIT 1""",
        (now.timestamp(),),
    ).fetchone()


def behavior_deadline(config):
    deadline = config.get("behavior_due_at")
    if deadline is not None and config["history"].get("last_event_at"):
        deadline = max(deadline, golem.parse_event_time(config["history"]["last_event_at"]).timestamp())
    return deadline


def wake_status(connection, config, now):
    """Report scheduler readiness without running a tick or preparing a turn."""
    status = config.get("lifecycle")
    if status:
        return {"status": status, "wake": status == "deleting"}
    tables = {row[0] for row in connection.execute(
        "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('activities','behavior_delivery')"
    )}
    delivery_due = "behavior_delivery" in tables and connection.execute(
        "SELECT 1 FROM behavior_delivery WHERE status='pending' LIMIT 1"
    ).fetchone() is not None
    dispatch = {"delivery_due": delivery_due}
    if world.pending(connection, config):
        dispatch["world_action_due"] = True
    if has_unparked_pending(connection):
        return {"status": "ready", "wake": True, "reason": "pending_decision", **dispatch}
    if (config.get("character_id") and "behavior_settings" not in config
            and not config.get("behavior_opt_out")):
        # The regular runtime seeds new timers. A read-only preflight cannot.
        return {"status": "ready", "wake": True, "reason": "schedule_setup", **dispatch}
    if "activities" in tables and missed_activity_completion(connection):
        return {"status": "ready", "wake": True, "reason": "activity_recovery", **dispatch}

    deadline = behavior_deadline(config)
    if deadline is None:
        deadline = config["idle_at"]
        reason = "idle_timer"
    else:
        reason = "behavior_timer"
    ready_event = next_queued_event(connection, now)
    queued = ready_event["due"] if ready_event is not None else connection.execute(
        "SELECT min(due) FROM events WHERE status='queued'"
    ).fetchone()[0]
    event_precedes_clock = ready_event is not None and json.loads(ready_event["input"])["kind"] != "incoming"
    if queued is not None and (event_precedes_clock or queued < deadline or (queued == deadline and reason == "idle_timer")):
        deadline, reason = queued, "scheduled_event"
    if deadline <= now.timestamp():
        result = {"status": "ready", "wake": True, "reason": reason, **dispatch}
        if reason == "scheduled_event" and "activities" in tables:
            status, _, _ = scheduled_sleep_maintenance(connection, config, now)
            if status == "ready":
                result["maintenance_due"] = True
        return result
    return {"status": "idle", "wake": False, **dispatch,
            "next_wake_at": datetime.fromtimestamp(deadline, timezone.utc).isoformat()}


def scheduled_sleep_maintenance(connection, config, now):
    """Check whether a sleep completion can run before the next character decision."""
    if has_unparked_pending(connection):
        return "waiting_for_host", None, None
    sleep = active_activity(connection)
    if (config["history"].get("activity") != "sleeping" or not sleep
            or sleep["state"] != "sleeping" or sleep["status"] != "active"):
        return "idle", None, None
    event = next_queued_event(connection, now)
    if event is None:
        return "idle", None, None
    if event["id"] != sleep["due_event_id"]:
        return "waiting_for_host", None, None
    if sleep["data"].get("effects") or sleep["data"].get("topic"):
        return "waiting_for_host", None, None
    timer = behavior_deadline(config)
    if timer is not None and timer <= event["due"]:
        return "waiting_for_host", None, None

    at = datetime.fromtimestamp(event["due"], timezone.utc)
    last_at = golem.parse_event_time(config["history"].get("last_event_at") or sleep["started_at"])
    at = max(at, last_at)
    if at > now:
        return "idle", None, None
    minutes = config["history"].get("minutes_asleep", 0) + (at - last_at).total_seconds() / 60
    if dreams.opportunity_due(config, minutes):
        return "waiting_for_host", None, None
    return "ready", {**dict(event), "activity_id": sleep["id"]}, at


def maintain_scheduled_sleep(connection, config, now):
    """Complete an accepted sleep timer without preparing a character decision."""
    status, event, at = scheduled_sleep_maintenance(connection, config, now)
    if status != "ready":
        return {"status": status}
    # Only the accepted timer drives this transition. No input from the
    # maintenance caller becomes a stimulus, a reply, or a memory.
    tick, _, _, _ = body_tick(config, {"activity": "awake", "event_at": at.isoformat(),
                                      "event_label": event["id"]}, connection=connection)
    config["history"] = tick["next_history"]
    dream = dreams.recollection(config.get("sleep_dream", {}))
    if dream:
        config["waking_dream"] = {**dream, "at": at.isoformat()}
    activity_id = event["activity_id"]
    connection.execute("UPDATE activities SET status='due' WHERE id=?", (activity_id,))
    apply_activity_decision(connection, {"op": "complete", "id": activity_id}, event["id"], at.isoformat())
    connection.execute("UPDATE events SET status='maintained' WHERE id=?", (event["id"],))
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"status": "woke"}


def advance(connection, config, now, allow_idle=True, *, allow_autonomous=True, world_snapshot=None):

    if has_unparked_pending(connection):
        return {"status": "waiting_for_host"}
    recover_missed_activity_completion(connection, config["history"])
    row = next_queued_event(connection, now)
    queued_event = json.loads(row["input"]) if row else None
    deadline = behavior_deadline(config)
    # A ready queued event always takes precedence over the overdue periodic
    # timer: an autonomous turn must never preempt or coalesce a user message.
    # Missed offline ticks still collapse into this one evaluation.
    autonomous = (allow_autonomous and deadline is not None and deadline <= now.timestamp()
                  and row is None)
    if row and not autonomous:
        event = queued_event
        at = datetime.fromtimestamp(row["due"], timezone.utc)
    elif autonomous or (allow_idle and deadline is None and now.timestamp() >= config["idle_at"]):
        at = datetime.fromtimestamp(row["due"], timezone.utc) if row else now
        event = {"id": f"idle:{at.isoformat()}", "kind": "idle"}
        if autonomous:
            event["trigger"] = "behavior_timer"
            config["behavior_due_at"] = now.timestamp() + config["behavior_settings"]["interval_seconds"]
        connection.execute(
            "INSERT INTO events (id, due, input) VALUES (?, ?, ?)",
            (event["id"], at.timestamp(), json.dumps(event)),
        )
    else:
        return {"status": "idle"}

    stimulus = {**event.get("stimulus", {}), "event_label": event["id"], "event_at": at.isoformat()}
    try:
        current_dimensions = expectation_dimensions(event)
        tick, card, durable, state = body_tick(config, stimulus, event=event, connection=connection)
    except (ValueError, TypeError, KeyError) as exc:
        if event["kind"] == "idle":
            raise
        connection.execute(
            "UPDATE events SET status = 'failed', decision = ? WHERE id = ?",
            (json.dumps({"error": str(exc)}), event["id"]),
        )
        return {"status": "failed", "id": event["id"], "error": str(exc)}

    full_recent = recent_events(connection, since_timestamp=at.timestamp() - ACTIVE_MEMORY_WINDOW_SECONDS)
    recent = compact_recent_events(full_recent)
    # The full tick remains available for the physiology/appraisal contract.
    # Recalled memories and current goals already appear at top level.
    compact_tick = {key: value for key, value in tick.items()
                    if key not in ("recalled_memories", "current_goals")}
    relationship = state.get("relationship_state")
    if relationship:
        target = relationship["target"]
        current_dimensions["relationship"] = {**relationship["values"], "target": target}
        for bond in card.get("relationships") or []:
            if isinstance(bond, dict) and bond.get("other") == target:
                relationship["card_context"] = {k: bond[k] for k in ("dynamic", "notes") if bond.get(k)}
                break
    rel_expects = relevant_expectations(config.get("expectations", {}), event, recent)
    forecasts = {topic: contextual_forecast(config, topic, current_dimensions, at.isoformat())
                 for topic in rel_expects}
    if event.get("expectation"):
        forecasts[topic_key(event["topic"])] = event["expectation"]
    rel_target = relationship["target"] if relationship else resolve_relationship_target(event)
    recall_event, recall_stimulus = event, stimulus
    reflecting = event["kind"] == "idle" and tick["next_history"]["activity"] != "sleeping"
    if reflecting:
        trigger = next((entry for entry in reversed(full_recent) if entry["status"] == "resolved"), None)
        if trigger and trigger["event"]["kind"] != "idle":
            recall_event = dict(trigger["event"])
            decision = trigger["decision"]
            details = (recall_event.get("context"), decision.get("action"), decision.get("outcome"))
            recall_event["context"] = " ".join(text for text in details if isinstance(text, str) and text.strip())
            recall_stimulus = recall_event.get("stimulus", {})
            rel_target = resolve_relationship_target(recall_event)
    sensory_cues = tick["golem_meta"].get("sensory_memory_cues", [])
    search_sensory_cues = sensory_cues
    pending_recall = config["history"].get("pending_memory_recall")
    if pending_recall:
        elapsed = (at - golem.parse_event_time(pending_recall["at"])).total_seconds()
        if elapsed <= MEMORY_FOLLOW_UP_SECONDS:
            search_sensory_cues = list(dict.fromkeys([*sensory_cues, *pending_recall["sensory_cues"]]))
        if pending_recall["deliberate_cues"]:
            recall_stimulus = {
                **recall_stimulus,
                "memory_cues": [*(recall_stimulus.get("memory_cues") or []), *pending_recall["deliberate_cues"]],
            }
            recall_event = {**recall_event, "stimulus": recall_stimulus}
    merged_memories = []
    seen_mem_ids = set()
    for mem in (
        *(tick.get("recalled_memories") or []),
        *recall_stored_memories(connection, recall_event, recall_stimulus, limit=3 if reflecting else 8,
                                authored=state.get("memories") or {}, stamp=state.get("_memory_version", ""),
                                at=at.isoformat(), sensory_cues=search_sensory_cues),
        *recall_past_episodes(connection, recall_event, at.timestamp() - ACTIVE_MEMORY_WINDOW_SECONDS,
                             recent_after=(at - timedelta(days=recall.RECENT_MEMORY_DAYS)).timestamp(),
                             target=rel_target, limit=2 if reflecting else 4, sensory_cues=search_sensory_cues),
    ):
        mem_id = mem.get("id")
        if mem_id and mem_id not in seen_mem_ids:
            seen_mem_ids.add(mem_id)
            merged_memories.append(mem)
    last_contact = last_incoming(connection, at.timestamp())
    elapsed_seconds = tick["golem_meta"]["elapsed_ms"] / 1000
    # Exact seconds plus a humanized reading and a subjective estimate: models
    # misjudge raw durations, so the packet carries both ("5 minutes" vs "an hour").
    time_scale = golem_time.subjective_time_scale(tick["psychosomatic_snapshot"])
    scene_time = {
        "elapsed_seconds": elapsed_seconds,
        "elapsed": golem_time.human_duration(elapsed_seconds),
        "subjective_elapsed": golem_time.human_duration(elapsed_seconds * time_scale),
        "time_scale": time_scale,
    }
    # A wall clock, when the character's home timezone is known (runtime
    # config wins over the card, so a host can relocate a character without
    # editing her card). Gaps alone collapse a rapid batch of messages
    # describing hours of scenes into "moments" with no time of day.
    timezone_name = config.get("timezone") or card.get("timezone")
    if timezone_name:
        scene_time.update(golem_time.local_clock(at, timezone_name))
    if last_contact:
        gap = at.timestamp() - last_contact["due"]
        scene_time["seconds_since_last_incoming"] = gap
        scene_time["since_last_incoming"] = golem_time.human_duration(gap)
        scene_time["subjective_since_last_incoming"] = golem_time.human_duration(gap * time_scale)
    if event["kind"] == "incoming" and rel_target:
        previous = last_incoming(connection, at.timestamp(), rel_target)
        if previous:
            gap = at.timestamp() - previous["due"]
            scene_time["previous_contact"] = {
                "event_id": previous["id"],
                "at": datetime.fromtimestamp(previous["due"], timezone.utc).isoformat(),
                "elapsed_seconds": gap,
                "elapsed": golem_time.human_duration(gap),
                "subjective_elapsed": golem_time.human_duration(gap * time_scale),
                **({"topic": previous["topic"]} if previous["topic"] else {}),
            }
    voice_drift = golem_voice.analyze_voice_drift(full_recent, card)
    request = {
        **({"character_id": config["character_id"]} if config.get("character_id") else {}),
        **({"relationship_state": relationship} if relationship else {}),
        "identity_anchor": build_identity_anchor(card, state),
        "voice_contract": golem_voice.build_voice_contract(card),
        "voice_guidance": golem_voice.build_voice_guidance(
            card,
            tick["psychosomatic_snapshot"],
            relationship_target=rel_target,
            drift=voice_drift or None,
        ),
        "dialect": config.get("dialect"),
        "event": event, "at": at.isoformat(), "scene_time": scene_time,
        **({"recalled_memories": merged_memories} if merged_memories else {}),
        **({"sensory_memory_cues": sensory_cues} if sensory_cues else {}),
        "tick": compact_tick,
        "character": {key: config[key] for key in ("card", "slug", "log")},
        "expectations": rel_expects,
        "situational_expectations": forecasts,
        "motivations": goal_evolution.current_motivations(card.get("motivations", {}), config.get("motivation_changes")),
        "motivation_evidence": config.get("motivation_evidence", {}),
        "incentives": card.get("incentives", {}),
        "goals": card.get("goals", {}), "goal_updates": (durable or {}).get("goal_updates", {}),
        "current_goals": tick.get("current_goals", {}),
        "goal_evidence": config.get("goal_evidence", {}),
        "recent": recent,
        "active_memory_window_seconds": ACTIVE_MEMORY_WINDOW_SECONDS,
    }
    if "notebook_page" in config:
        request["notebook_page"] = config.pop("notebook_page")
    request["physical_intensity"] = recall.physical_intensity(tick["psychosomatic_snapshot"]["autonomic_state"])
    dream_offer = dreams.opportunity(connection, config, tick, state.get("memories") or {})
    if dream_offer:
        request["dream_opportunity"] = dream_offer
    if tick["next_history"]["activity"] != "sleeping":
        waking_trace = config.get("waking_dream") or dreams.recollection(config.get("sleep_dream", {}))
        if waking_trace:
            request["waking_dream"] = waking_trace
    if event.get("activity_due"):
        activity_row = connection.execute("SELECT * FROM activities WHERE id=?",
                                          (event["activity_due"],)).fetchone()
        if activity_row and activity_row["status"] == "active":
            connection.execute("UPDATE activities SET status='due' WHERE id=?", (event["activity_due"],))
        request["activity"] = active_activity(connection)
    else:
        request["activity"] = active_activity(connection)
    if "behavior_settings" in config:
        rel_baselines = {bond["other"]: {key: value for key, value in bond.items()
                                          if key not in ("other", "dynamic", "notes")}
                         for bond in card.get("relationships") or []
                         if isinstance(bond, dict) and bond.get("other")}
        request["behavior_context"] = behavior.context(
            connection, config, event, tick["psychosomatic_snapshot"]["autonomic_state"],
            request["activity"], rel_target, now,
            " ".join([message_text(event), *(memory["summary"] for memory in merged_memories
                                             if isinstance(memory.get("summary"), str))]),
            baselines=rel_baselines,
        )
        if event["kind"] != "incoming" and tick["next_history"]["activity"] != "sleeping":
            interests = [item for item in request["identity_anchor"].get("pleasure_sources") or []
                         if isinstance(item, str) and item.strip()][:4]
            projects = [
                {"id": key, "objective": goal["objective"]}
                for key, goal in request["current_goals"].items()
                if goal.get("status", "active") == "active" and goal.get("objective")
            ][:4]
            if interests:
                request["behavior_context"]["interests"] = interests
            if projects:
                request["behavior_context"]["projects"] = projects
    activity = request["activity"] or {}
    if (tick["next_history"]["activity"] == "sleeping" and activity.get("state") == "sleeping"
            and activity.get("status") == "due" and activity.get("due_event_id") == event["id"]):
        trace = dreams.recollection(config.get("sleep_dream", {}))
        if trace:
            request["waking_dream"] = {**trace, "at": request["at"]}
    request["behavior_guidance"] = {
        "affect_and_action": "Golem has calculated the emotion values. Choose what, if anything, to do or show.",
        "identity_first_rule": (
            "Use identity_anchor as your starting voice. Choose how to speak or show what the body feels. "
            "Your dialect is a current preference. Vary your expression for the listener and moment. "
            "To adopt or revise a lasting dialect, return dialect as a short description in your decision. "
            "Omit it to keep your preference or return null to clear it. "
            "Access only recalled_memories surfaced for this turn; do not load full log history into context. "
            "Avoid therapist-style paraphrasing, validation fillers, or repeating ambient somatic cues."
        ),
        "enforcement_rules": {
            "identity_lock": [
                "YOU ARE THE CHARACTER IN identity_anchor. You are NOT an AI assistant, therapist, coach, or narrator.",
                "DO NOT break character, acknowledge being an AI/model, or reference prompts, logs, snapshots, or system rules.",
                "DO NOT default to generic helpful, validating, or clinical/therapy language. Speak from the character's voice, motivations, and cognitive_bias.",
            ],
            "hard_bans": [
                "STRICTLY OBEY every item in identity_anchor.voice.hard_bans. Any violation is NOT ALLOWED.",
                "If a draft violates hard_bans, stop and rewrite it from voice.baseline and generative_stance before outputting.",
            ],
            "anti_echo_and_presence": [
                "DO NOT echo, repeat, or paraphrase the user's words back as a conversational crutch.",
                "DO NOT hold or summarize the whole conversation history. React to what is happening NOW inside the active 2-hour window and current tick.",
            ],
            "memory_and_state_boundaries": [
                "ONLY reference memories in recent (last 2 hours) or explicitly surfaced recalled_memories for this turn.",
                "DO NOT load full log history and DO NOT invent or backfill unretrieved memories; if not recalled, admit not recalling or deflect in character.",
                "DO NOT contradict the current Golem psychosomatic_snapshot or active activities.",
            ],
            "pre_output_check": [
                "Before finalizing any reply, verify silently:",
                "1. Does this sound like THIS character specifically, rather than a generic helpful LLM?",
                "2. Did I avoid echoing the user and instead react from my own stance?",
                "3. Did I obey all hard_bans and memory/Golem boundaries?",
                "If any check fails, discard and rewrite.",
            ],
        },
        "body_pressure_is_not_an_action_order": True,
        "avoid_automatic_echo_or_repetition": (
            "Hunger, fatigue, and stress describe bodily pressure; they do not require repeating an action "
            "or mirroring the user's words, phrasing, movement, or behavior. Repeat or mirror only when "
            "the character has an independent, context-supported reason. If a prior action made no progress, "
            "choose a different response, defer, or explain the obstacle."
        ),
        "recent_action_pattern": repeated_action_pattern(full_recent),
        "recent_reply_pattern": repeated_reply_pattern(full_recent),
        "voice_drift": voice_drift,
    }
    # Surface needs as observations for Simulacra. These are prompts for
    # appraisal, never automatic action orders or claims about available food.
    body = tick["psychosomatic_snapshot"]["autonomic_state"]
    pressing = pressing_needs(body)
    request["maintenance_needs"] = {
        **{key: tick["next_history"][key] for key in ("last_wake_at", "last_wake_event_id", "hours_since_wake")
           if key in tick["next_history"]},
        "hunger": body["hunger"], "fatigue": body["fatigue"],
        "sleep_debt": body["sleep_debt"], "activity": body["activity"],
        # Wired to the pressure bands: this flag finally means "a need is being
        # felt now", instead of a value that never fired.
        "suggested_evaluation": bool(pressing),
    }
    echo = body_echo(full_recent, at)
    if echo:
        request["body_echo"] = echo
    if pressing:
        request["pressing_needs"] = pressing
        request["maintenance_needs"]["pressing"] = [item["need"] for item in pressing]
    # Operator surface: remember when each need became pressing so `status` can
    # flag the ones that stayed pressing too long.
    since = dict(config.get("pressing_since") or {})
    for item in pressing:
        since.setdefault(item["need"], at.isoformat())
    for need in list(since):
        if need not in {item["need"] for item in pressing}:
            since.pop(need)
    config["pressing_since"] = since
    if not since:
        config.pop("pressing_since")
    learned = relevant_learned_observations(connection, event, RECENT_LIMIT)
    if "topic" in event or learned:
        request["learned"] = learned
    shelf = reading.shelf_payload(config)
    if shelf:
        request["reading_shelf"] = shelf
    passage = reading.chunk_for(
        config, request["activity"],
        sleeping=tick["next_history"]["activity"] == "sleeping")
    if passage:
        request["reading"] = passage
    if "behavior_context" in request:
        observations = None
        if world_snapshot is not None or config.get("world_results"):
            available = world.inventory(world_snapshot if world_snapshot is not None else {})
            if world_snapshot is not None:
                observations = available["observations"]
            branches = set()
            if config.get("character_id") and tick["next_history"]["activity"] != "sleeping":
                branches = {item["id"] for item in request["behavior_context"]["possibilities"]
                            if item["available"] and item["id"] in config["behavior_settings"]["capabilities"]}
            available["tools"] = [tool for tool in available["tools"] if tool["branch"] in branches]
            recent_action_ids = {item.get("behavior_resolution", {}).get("action_id") for item in recent}
            if event.get("world_result"):
                recent_action_ids.add(event["world_result"]["action_id"])
            results = [entry for entry in config.get("world_results", []) if entry["action_id"] not in recent_action_ids]
            if results:
                available["results"] = results
            request["world"] = available
        drives.advance(config, request, tick["psychosomatic_snapshot"], observations=observations)
    outstanding = world.outstanding(connection, config)
    focus.prepare(config, request, outstanding)
    initiative.prepare(config, request, outstanding)
    pursuit_result, confirmed = initiative.result(connection, event, request.get("activity"))
    if pursuit_result:
        request["initiative_result"] = pursuit_result
        request["initiative_result_confirmed"] = confirmed
    surfaced = residue.relevant_for_event(
        connection, event, request.get("current_goals") or {}, request["at"],
    )
    if surfaced:
        request["decision_residue"] = surfaced
    config["history"] = tick["next_history"]
    config["idle_at"] = (now + timedelta(seconds=config["idle_seconds"])).timestamp()
    # Periodic database compression: archive resolved requests at most once per
    # compaction interval (default 48h) and checkpoint the WAL.
    db_mod.maybe_compact_database(connection, config, at)
    connection.execute("UPDATE runtime SET data = ? WHERE id = 1", (json.dumps(config),))
    connection.execute(
        "UPDATE events SET status = 'pending', request = ? WHERE id = ?",
        (json.dumps(request, separators=(",", ":")), event["id"]),
    )
    return {"status": "pending", "id": event["id"]}
