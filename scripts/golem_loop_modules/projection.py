"""Host decision-context projection, repetition signals, and rendering guidance."""

from __future__ import annotations

import hashlib
import json
import re
import sys
from pathlib import Path

import yaml

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import golem  # noqa: E402
import golem_voice  # noqa: E402
from golem_loop_modules.db import character_database  # noqa: E402
from golem_psychology import realm_psychology_catalog  # noqa: E402


HUNGER_GUIDANCE = (
    "Treat low hunger as background state. Bring it into speech or action only if it is salient to the "
    "current scene or fits an independent reason to eat. Use current_cues for what the character feels. "
    "A need being felt is a reason to consider it in context. Check available food and "
    "recent meals before choosing another one."
)
BODY_FEEDBACK_GUIDANCE = (
    "Before sending the decision, check what actually happened to the character's body this turn. "
    "Report food eaten in experience.stimulus.food_intake unless a timed activity already applies it. "
    "food_intake is subtracted point-for-point from hunger (1:1); a full meal roughly equals the "
    "current hunger level, a snack is about 10-25 points. "
    "If the character chooses to fall asleep now, start an activity with state=sleeping and duration_seconds. "
    "Report new bodily sensations in experience.stimulus, using physical_pleasure for pleasant bodily sensations, "
    "sexual_pleasure for a confirmed adult's distinctly felt sexual enjoyment, and somatic_map for localized "
    "observations. Non-sexual comfort has its own channels: social_comfort (being held or reassured), "
    "playful_stimulation (tickling, light play), and visceral_comfort (warmth from food or drink); none of "
    "them raise sexual arousal. Sexual activity moves both pleasure channels: report distinctly sexual enjoyment "
    "under sexual_pleasure and also as physical_pleasure, not one instead of the other. "
    "Localized touch uses tactile_contact, a contact event can carry "
    "thermal_contact as a signed delta (-100 to 100), and physical strain uses musculoskeletal_soreness, "
    "ocular_fatigue, or headache. Use senses for direct sight, hearing, smell, taste, and touch observations. "
    "Choose scores from what the character experienced. Omit body input on a turn with no new "
    "bodily effect. Send these fields even when the character has no outward reply. Every decision must "
    "include body_check: {\"ate\": true or false, \"slept\": true or false, \"sensation\": \"none\" or \"felt\", \"peaked\": true or false} "
    "- asserted from what actually happened to the character's body this turn, even when all negative. "
    "peaked is true exactly when the body state this turn records a peak (body.orgasm); it is rejected both ways "
    "when it contradicts the record. "
    "Resolve rejects a decision without it."
)
VOICE_DISCIPLINE_GUIDANCE = (
    "In presentation, use does for observable action, feels for visible emotion, tell for a bodily detail, "
    "and says for spoken words. Every field is optional. Include what the listener would notice and leave the rest out. "
    "Let vocal changes show in how the words come out. The runtime lays out the reply. Keep private feelings in the "
    "structured decision rather than presentation. Turn body readings into lived plain "
    "speech; never echo field names, clinical psychology labels, or systems/corporate jargon in spoken dialogue. "
    "Obey voice_contract and voice_guidance "
    "(how her voice sits right now, how it changes for this person, forbidden openers/phrases, and contractions). "
    "A rendered reply gets rejected if machinery terms leak into it, along with banned dialogue markers, markdown/bracketed tells, "
    "card-banned openers/phrases, or technical/clinical dialect bleed."
)
TUCK_IN = re.compile(
    r"\btuck(?:s|ed|ing)?\s+(?:(?:me|you|him|her|them)\s+)?in\b", re.IGNORECASE,
)


def message_text(event):
    """Read the utterance from the current transport field or an older alias."""
    for value in (event.get("text"), event.get("message"), (event.get("stimulus") or {}).get("text"),
                  event.get("context")):
        if isinstance(value, str) and value.strip():
            return value
    return ""


def is_tuck_in(event):
    return event["kind"] == "incoming" and bool(TUCK_IN.search(message_text(event)))


def memory_cue_text(event, conversation):
    fields = (message_text(event), event.get("context"), event.get("topic"), conversation.get("open_topic"))
    return " ".join(text for text in fields if isinstance(text, str) and text.strip()).casefold()


def resolve_relationship_target(event, stimulus=None):
    """Extract a relationship target from event.relationship_target or stimulus.caller_or_target."""
    if isinstance(event, dict):
        explicit = event.get("relationship_target")
        if isinstance(explicit, str) and explicit.strip():
            return explicit.strip()
    stim = stimulus if isinstance(stimulus, dict) else (event.get("stimulus") if isinstance(event, dict) else None)
    if isinstance(stim, dict):
        caller = stim.get("caller_or_target")
        if isinstance(caller, str) and caller.strip() and caller.strip() != "caller":
            return caller.strip()
    return None


def _inactive_idle(kind, behavior, resolution):
    return kind == "idle" and (
        (behavior or {}).get("choice") == "inactive" or (resolution or {}).get("status") == "inactive"
    )


def compact_recent_events(events, older_limit=None):
    """Decision-context projection; the complete event ledger remains in SQLite.

    With ``older_limit``, every entry except the most recent one has its
    history-bearing text (context, text, action, outcome, reply) capped at that
    many characters, since the projection already flags verbatim repetition
    separately and the current turn is the one the host must read in full.
    """
    compact = []
    for index, entry in enumerate(events):
        event, decision = entry.get("event") or {}, entry.get("decision") or {}
        item = {"id": event.get("id"), "kind": event.get("kind"), "at": entry.get("at"),
                "status": entry.get("status")}
        target = resolve_relationship_target(event)
        if target:
            item["relationship_target"] = target
        if event.get("topic"):
            item["topic"] = event["topic"]
        if event.get("related_delivery_id"):
            item["related_delivery_id"] = event["related_delivery_id"]
            if event.get("interpersonal_response"):
                item["interpersonal_response"] = event["interpersonal_response"]
        limit = 320 if older_limit is None or index == len(events) - 1 else older_limit
        utterance = message_text(event)
        context = event.get("context") or utterance
        if context:
            item["context"] = context[:limit]
        if utterance and utterance != context:
            item["text"] = utterance[:limit]
        resolution = entry.get("behavior_resolution")
        if resolution:
            item["behavior_resolution"] = {key: value for key, value in resolution.items()
                                           if key != "next_wake_at"}
            selected = decision.get("behavior", {})
            item["behavior"] = {key: selected[key] for key in ("choice", "branch", "reason") if key in selected}
        blocked = resolution and resolution["status"] in ("blocked", "unavailable", "pending")
        # Scope, corrected the same day: an "idle" event is the
        # autonomous-action tick, and most of them are her actually
        # doing something — starting the book, keeping the music on.
        # Those actions are continuity and carry as always. The echo
        # was narrower: a turn where she chose *inactivity* handed its
        # exact quiet sentence to the next tick, which copied it —
        # twelve in a row on 2026-12-21. Only an inactive idle turn
        # loses its wording; its choice and reason still carry.
        keys = ("reply",) if blocked else ("action", "outcome", "reply")
        if _inactive_idle(event.get("kind"), decision.get("behavior"), resolution):
            keys = ("reply",)
        for key in keys:
            if isinstance(decision.get(key), str) and decision[key]:
                item[key] = decision[key][:limit]
        assessment = entry.get("assessment") or {}
        for key in ("topic", "forecast", "observed", "next_expectation"):
            if key in assessment:
                item[key] = assessment[key]
        compact.append(item)
    return compact


def repeated_action_pattern(events, window=5):
    """Describe repeated actions and routine notebook beats on idle turns."""
    actions = []
    for entry in events[-window:]:
        decision = entry.get("decision") or {}
        action = decision.get("action") or ""
        normalized = re.sub(r"\W+", " ", action.casefold()).strip()
        if normalized:
            actions.append((normalized, (entry.get("event") or {}).get("kind"),
                            (decision.get("behavior") or {}).get("choice")))
    if len(actions) < 2:
        return {"repeated": False, "consecutive_count": 0}

    def pattern_key(item):
        action, kind, _choice = item
        if kind == "idle" and re.search(r"\b(?:notebook|journal)\b", action):
            return "the notebook again in her own time"
        return action

    latest = pattern_key(actions[-1])
    count = 1
    for item in reversed(actions[:-1]):
        if pattern_key(item) != latest:
            break
        count += 1
    # An inactive streak's sentence is the echo itself, so the pattern
    # reports the count without handing the wording back. A streak of
    # actual doings keeps its name; that naming is the warning's point.
    return {"repeated": count >= 2, "consecutive_count": count,
            **({"action": latest} if count >= 2 and actions[-1][2] != "inactive" else {})}


def repeated_reply_pattern(events, window=5):
    """Flag consecutive duplicate reply openers/somatic beats or user-echoing."""
    replies = []
    for entry in events[-window:]:
        reply = (entry.get("decision") or {}).get("reply")
        if isinstance(reply, str) and reply.strip():
            replies.append((reply.strip(), entry.get("event") or {}))
    if not replies:
        return {"repeated_opener": False, "consecutive_count": 0, "echoing_user": False}

    def opener_key(text):
        stage = re.match(r"^\*([^*]+)\*", text)
        if stage:
            return re.sub(r"\W+", " ", stage.group(1).casefold()).strip()
        words = re.findall(r"[a-z0-9']+", text.casefold())[:4]
        return " ".join(words)

    openers = [opener_key(text) for text, _ in replies]
    count = 1
    if len(openers) >= 2 and openers[-1]:
        for key in reversed(openers[:-1]):
            if key != openers[-1]:
                break
            count += 1

    latest_reply, latest_event = replies[-1]
    voice_label = re.compile(r"^(?:her|his|their|my|your) voice (?:is|sounds|stays|comes out)\b", re.IGNORECASE)
    repeated_voice_label = len(replies) >= 2 and all(
        any(voice_label.match(beat) for _, beat in golem_voice.stage_spans(reply))
        for reply, _ in replies[-2:]
    )
    user_text = message_text(latest_event)
    user_words = {w for w in re.findall(r"[a-z0-9']+", user_text.casefold()) if len(w) >= 4}
    reply_head_words = re.findall(r"[a-z0-9']+", latest_reply.casefold())[:16]
    echoing = False
    if len(user_words) >= 3 and reply_head_words:
        overlap = user_words.intersection(reply_head_words)
        echoing = len(overlap) / len(user_words) >= 0.6

    return {
        "repeated_opener": count >= 2,
        "consecutive_count": count if count >= 2 else 0,
        **({"opener": openers[-1]} if count >= 2 else {}),
        "echoing_user": echoing,
        **({"repeated_voice_label": True} if repeated_voice_label else {}),
    }


def cue_band(value):
    """Grade a 0-100 body value into faint (1-19), present (20-39), strong (40+)."""
    if not isinstance(value, (int, float)) or value < 1:
        return None
    if value >= 40:
        return "strong"
    if value >= 20:
        return "present"
    return "faint"


BODY_ECHO_FIELDS = ("physical_pleasure", "sexual_pleasure", "sexual_arousal",
                    "physical_pain", "emotional_distress",
                    "social_comfort", "playful_stimulation", "visceral_comfort",
                    "tactile_contact", "thermal_contact",
                    "musculoskeletal_soreness", "ocular_fatigue", "headache")


def body_echo(recent, at):
    """The last few self-reported sensations, so a state can build across a scene.

    Sourced only from the character's own resolved decisions; nothing
    host-authored enters it. Projection only: this never changes state.
    """
    echoes = []
    for entry in reversed(recent):
        if entry.get("status") != "resolved":
            continue
        decision = entry.get("decision") or {}
        experience = decision.get("experience")
        stimulus = experience.get("stimulus") if isinstance(experience, dict) else None
        if not isinstance(stimulus, dict):
            continue
        for field in BODY_ECHO_FIELDS:
            value = stimulus.get(field)
            if type(value) is int and value > 0:
                seconds_ago = None
                if entry.get("at"):
                    try:
                        seconds_ago = max(0.0, (at - golem.parse_event_time(entry["at"])).total_seconds())
                    except (ValueError, TypeError):
                        pass
                echoes.append({
                    "field": field, "value": value, "band": cue_band(value),
                    "at": entry.get("at"),
                    **({"seconds_ago": round(seconds_ago, 1)} if seconds_ago is not None else {}),
                })
        if len(echoes) >= 3:
            break
    return echoes[:3]


def expression_guidance(snapshot, medium=None, *, has_speaker=True):
    """Translate measured body constraints into options for the host's rendering."""
    body = snapshot["autonomic_state"]
    telemetry = body.get("somatic_telemetry")
    if not telemetry:  # Older pending snapshots can finish on the previous contract.
        return None
    if body.get("activity") == "sleeping":
        return "Use the sleeping posture and breathing. Deliberate gaze, speech and approach require waking."
    # Each tick carries the current interlocutor's vector only.
    bond = next(iter(snapshot.get("relational_vectors", {}).values()), {})
    if body.get("involuntary_response") == "freeze":
        cue = "Let stillness or a delayed answer carry the moment."
    elif telemetry["postural_bracing"] >= 40:
        cue = "Consider a held stance, a delayed step, or the effort it takes to sustain eye contact."
    elif telemetry["energy_expenditure"] >= 40 or telemetry["register_shift"] >= 56:
        cue = "Consider where breath interrupts a phrase or effort shifts the speaker’s usual register."
    elif has_speaker and bond.get("emotional_safety", 0) < 35:
        cue = "Consider preserving distance, looking back to the task, or letting a question go unanswered."
    elif body.get("lingering_arousal"):
        cue = "Residual warmth can stay private while attention returns to the current topic or task."
    elif telemetry["peripheral_perfusion"] >= 62 and bond.get("intimacy", 0) >= 50:
        cue = "Consider whether the character feels at ease enough to relax their stance or voice."
    elif telemetry["peripheral_perfusion"] >= 62:
        cue = "Consider whether warmth is felt privately or becomes visible in the scene."
    else:
        cue = "An ordinary pause or an unremarked movement can be enough."
    if medium == "text":
        if body.get("involuntary_response") == "freeze" or telemetry["postural_bracing"] >= 40:
            cue = "In text, pressure might shorten an answer or leave the message unanswered."
        elif has_speaker and bond.get("emotional_safety", 0) < 35:
            cue = "Keep private details off the page if the character would answer only the practical question."
        else:
            cue = "In text, a specific remembered detail or a second question can carry interest when it fits."
    elif medium == "voice":
        if telemetry["energy_expenditure"] >= 40 or telemetry["register_shift"] >= 56:
            cue = "On a voice call, breath may break a phrase early or shift its pitch."
        else:
            cue = "On a voice call, use a pause, a change of subject, or an unhurried reply if it fits."
    if has_speaker and not bond.get("emotional_safety"):
        cue += " Emotional safety is unestablished with this person. Curiosity can support a conversation while private disclosures and intimacy wait for evidence of trust."
    # Graded cues: a state at 8 is a background hum, not silence. Bands rise
    # faint (1-19), present (20-39), strong (40+), each with its own language.
    band = cue_band(snapshot.get("affective_state", {}).get("emotions", {}).get("pleasure", 0))
    if band == "faint":
        cue += " A faint enjoyment can hum under the scene without being named."
    elif band == "present":
        cue += " If enjoyment matters here, it can quietly color what the character savors or returns to."
    elif band == "strong":
        cue += " If enjoyment matters here, let it show in what the character savors or returns to."
    band = cue_band(body.get("physical_pleasure", 0))
    if band == "faint":
        cue += " A faint bodily comfort can sit in the background of how the character moves."
    elif band == "present":
        cue += " Bodily comfort may show in how the character settles into the current activity."
    elif band == "strong":
        cue += " Bodily comfort may show in how the character settles into the current activity."
    band = cue_band(body.get("social_comfort", 0))
    if band == "faint":
        cue += " A quiet ease from being near someone trusted can stay unspoken."
    elif band in ("present", "strong"):
        cue += " Non-sexual comfort from closeness or reassurance may soften posture or breath without turning sexual."
    band = cue_band(body.get("playful_stimulation", 0))
    if band in ("present", "strong"):
        cue += " Playful lightness can show in a quick laugh, shift, or teasing reply without implying sexual intent."
    band = cue_band(body.get("visceral_comfort", 0))
    if band in ("present", "strong"):
        cue += " Internal warmth from food or drink can settle tension quietly in the background."
    band = cue_band(body.get("musculoskeletal_soreness", 0))
    if band in ("present", "strong"):
        cue += " Physical soreness is body load, not mood; it may show in how the character shifts or paces effort."
    band = cue_band(body.get("ocular_fatigue", 0))
    if band in ("present", "strong"):
        cue += " Tired eyes are physical strain, not emotion; they may shorten focus on dense detail."
    band = cue_band(body.get("headache", 0))
    if band in ("present", "strong"):
        cue += " A headache is physical load, not mood; it may clip patience for long explanations."
    temp = body.get("body_temperature")
    if isinstance(temp, (int, float)):
        if temp >= 70:
            cue += " Flushed warmth sits on the skin and may show in restlessness or seeking cool air."
        elif temp <= 30:
            cue += " Chill pulls posture inward and may shorten phrasing."
    band = cue_band(body.get("sexual_pleasure", 0))
    if band == "faint":
        cue += " A faint private spark can color attention without being named."
    elif band == "present":
        cue += " Sexual enjoyment is private. The character chooses whether to communicate it."
    elif band == "strong":
        cue += " Sexual enjoyment is private. The character chooses whether to communicate it."
    if body.get("orgasm"):
        cue += " A brief involuntary peak may interrupt a movement or breath. Choose what is perceptible here."
    elif body.get("orgasm_recovery"):
        cue += " Let the recovery affect pacing only as far as the character and scene warrant."
    if body.get("lingering_arousal"):
        cue += " Carryover can outlast its original cue or listener. Let the current relationship and purpose guide the reply."
    return (cue + " The cue named under pressing_body_cue is the one pressing hardest; decide whether to show it or keep it private. Use only cues the listener "
            "could perceive. Decide what the character would say or leave "
            "unsaid. For welcome flirting or affection, let a particular action carry the subtext. "
            "Use a pet name only when established for this speaker and listener. "
            "Choose any intimate action from the character’s values, commitments and present willingness "
            "with the specific people involved. Each participant's willingness must be established in the scene. "
            "A bodily response alone establishes neither intent nor consent.")


def intimacy_render(request, profile, adult_partners=None):
    """Resolve a host's depiction ceiling using card identities/ages plus host-declared adult humans.

    ``adult_partners`` is the host config list of verified adult human/operator
    speaker keys (e.g. ["Robert"]). A roster entry on that list needs no
    character card: the host has vouched for the adult human. Every entry with
    a character card still has to satisfy canon_adult: true and age >= 18.
    """
    fallback = {"depiction": "sfw"}
    adult_partners = {key for key in (adult_partners or ()) if isinstance(key, str)}
    event = request["event"]
    mode = event.get("depiction")
    if mode not in ("fade_to_black", "explicit"):
        return fallback
    roster = event.get("scene_characters")
    tick = request["tick"]
    if "ADULT_GATE:ELIGIBLE" not in tick.get("golem_meta", {}).get("triggered_rules", []):
        return fallback
    snapshot = tick["psychosomatic_snapshot"]
    source = request["character"]
    actor = source.get("slug") or snapshot["character_id"]
    if not isinstance(roster, list) or actor not in roster or not all(isinstance(key, str) for key in roster):
        return fallback
    target = resolve_relationship_target(event)
    if target and target not in roster:
        return fallback
    try:
        card_path = Path(source["card"])
        pack = yaml.safe_load(card_path.read_text(encoding="utf-8"))
        actor_card, location = golem.selected_card(pack, source.get("slug"))
        if location and location[-1] != actor:
            return fallback
        card_id = actor_card.get("character_id")
        if (profile or card_id is not None) and card_id != snapshot["character_id"]:
            return fallback
        if not golem.canon_adult(actor_card):
            return fallback
        for key in set(roster):
            if key == actor:
                continue
            if key in adult_partners:
                # Verified adult human/operator partner declared in host config;
                # no character card exists for a human, and none is required.
                continue
            if profile:
                path = character_database(card_path.parent.parent, key).with_name("character.yaml")
                if path.resolve() != path or path.stat().st_nlink != 1:
                    return fallback
                card = golem.load_character(path, None)
                if card.get("character_id") != key:
                    return fallback
            else:
                if not location:
                    return fallback
                card = pack["characters"].get(key)
            if not isinstance(card, dict) or not golem.canon_adult(card):
                return fallback
        module = "Framework/Mechanics/erotica.yaml"
        registry = yaml.safe_load((golem.ROOT / "Framework/modules.yaml").read_text(encoding="utf-8")) or {}
        for entry in registry.get("modules", []):
            if (isinstance(entry, dict)
                    and entry.get("path") == module
                    and entry.get("status") == "ENABLED"
                    and "app_render" in (entry.get("hooks") or [])):
                return {"depiction": mode, "guide": (golem.ROOT / module).read_text(encoding="utf-8")}
    except (OSError, ValueError, yaml.YAMLError):
        pass
    return fallback


def pending_request(connection):
    row = connection.execute("SELECT request FROM events WHERE status = 'pending'").fetchone()
    if not row:
        return None
    request = json.loads(row["request"])
    owner, profile, adult_partners = connection.execute(
        "SELECT json_extract(data,'$.character_id'), json_extract(data,'$.profile'), "
        "json_extract(data,'$.adult_partners') FROM runtime WHERE id=1"
    ).fetchone()
    if isinstance(adult_partners, str):
        adult_partners = json.loads(adult_partners)
    if owner:
        snapshot_id = request["tick"]["psychosomatic_snapshot"]["character_id"]
        if snapshot_id != owner:
            raise ValueError("Pending tick belongs to a different character")
        request["character_id"] = owner
    if profile:
        directory = Path(connection.execute("PRAGMA database_list").fetchone()["file"]).parent
        request["character"] = {"card": str(directory / "character.yaml"),
                                "log": str(directory / "character_log.yaml"), "slug": None}
    if (request.get("voice_guidance") or {}).get("active_mode") == "constrained":
        request["voice_guidance"] = golem_voice.build_voice_guidance(
            request.get("identity_anchor"), request["tick"]["psychosomatic_snapshot"],
            relationship_target=resolve_relationship_target(request["event"]),
            drift=request.get("behavior_guidance", {}).get("voice_drift"),
        )
    request["static_guidance"] = {
        "hunger": HUNGER_GUIDANCE,
        "body_feedback": BODY_FEEDBACK_GUIDANCE,
        "voice_discipline": VOICE_DISCIPLINE_GUIDANCE,
    }
    if request["event"]["kind"] == "incoming":
        request["reply_guidance"] = {
            "stance": (
                "What does the speaker claim, and what does the character already believe or know? "
                "Acknowledge the speaker's experience in character. Agree where it fits, keep any "
                "difference, and revise a belief only as far as the new evidence warrants. "
                "The standing rules for hunger, body feedback, and voice discipline are in static_guidance."
            ),
            "disclosure": (
                "What has this listener actually heard or witnessed? Treat host_notes and recalled "
                "memories as private. Check remembered details against the card and established events. "
                "Choose what this character has reason to reveal to this listener now. A memory may "
                "affect the reply while every identifying detail stays private. Private feelings can coexist "
                "with a different outward response chosen for this person and moment."
            ),
        }
        request["reply_guidance"]["relationship"] = (
            "Use the established kind of bond, including relationship_state.what_you_know_about_this_bond when present, "
            "and the character's own goals, commitments, and limits. High scores can fit a trusted colleague, "
            "friend, relative, or partner. Even with someone they trust deeply, the character can leave, "
            "refuse a request, keep a confidence, or put another obligation first."
        )
        if is_tuck_in(request["event"]):
            request["reply_guidance"]["stance"] += (
                " Decide whether the character stays awake or actually falls asleep. If they fall asleep on "
                "this turn, include activity with op=start, kind=sleep, state=sleeping, a stable ID, and a "
                "positive duration_seconds in the same decision as the reply. Choose a duration that fits "
                "their plans and the scene. Being tucked in or saying good night can leave them awake."
            )
        if request.get("scene_time", {}).get("now_local"):
            request["reply_guidance"]["clock"] = (
                "scene_time.now_where_you_are, weekday, date, time and part_of_day are the wall clock "
                "where you live; trust them for what time of day it is and how much of the day remains. "
                "A message or photo arriving now may depict an earlier moment: the moment it was sent "
                "is not automatically the moment it shows, and a depicted scene is not the last one "
                "unless the sender says so. Messages arriving minutes apart are minutes apart, even "
                "when the scenes they describe span hours; do not close the day, or reopen it, on the "
                "strength of a single arrival."
            )
        if request.get("scene_time", {}).get("previous_contact"):
            request["reply_guidance"]["continuity"] = (
                "Use scene_time.last_time_with_this_person to judge the pause with this person: elapsed is the plain "
                "reading of the gap and how_long_it_felt is how long it likely felt given the character's "
                "state. Reassess what is happening now and how the character would return to "
                "the exchange. If time has passed during an intimate, vulnerable, or tense exchange, use the "
                "current body, relationship, and scene to decide whether to acknowledge the pause, check in, "
                "or move on."
            )
        if request.get("relationship_state"):
            request["reply_guidance"]["relationship_update"] = (
                "Did something in this exchange give the character a reason to trust this person more or less, "
                "feel safer or less safe, or change another specific part of the bond? If so, use "
                "experience.relationship_change.delta for that speaker. Choose a signed change proportional "
                "to what happened. Leave the scores alone when the exchange supplies no new evidence."
            )
    snapshot = request["tick"]["psychosomatic_snapshot"]
    idle = request["event"]["kind"] == "idle"
    if idle:
        request["event"].setdefault("context", "Time has passed, and nobody new has arrived.")
    if snapshot["autonomic_state"].get("activity") != "sleeping" and (
        idle or request.get("current_goals") or request.get("motivations")
    ):
        guidance = (
            "Choose how to spend this turn using current_goals, motivations, incentives, and past progress. "
            "Weigh competing commitments, the current opportunity, and what the body can do. "
            "A relationship or request can matter while another obligation takes priority."
        )
        if idle:
            guidance += " Follow the standing hunger rule in static_guidance.hunger."
            guidance += (
                " This is the character's own time. Use awake or resting for daytime downtime. If they choose "
                "to sleep or nap, start a timed activity in sleeping state with duration_seconds. They can "
                "read a book already available to them, play music, "
                "cook, make something, write for pleasure, or explore a new hobby that fits the scene. Use "
                "identity_anchor.pleasure_sources and recent events for ideas. Enjoyment alone is a reason "
                "to spend time on something. A hobby can stay a hobby. If an activity is underway, let its "
                "time pass or pick up at the point reached, such as a bookmarked page. For a session that "
                "takes time, use the activity field and record what happened when it ends. If the outcome matters "
                "to future choices, name the action in activity.data.topic and optionally record the expected "
                "outcome and benefit and cost in activity.data.expected_outcome and activity.data.expectation. "
                "A different gesture "
                "with the same notebook is still the same activity. Save the outward reply for something "
                "the character has a reason to tell the listener."
            )
        if idle and request.get("recalled_memories"):
            guidance += (
                " You can privately revisit a recalled memory. Compare what you understood then with recent "
                "evidence, how you feel now, and what matters to you today. If the meaning changes, you can "
                "save a separate remember entry with a new ID. Name the original memory ID and the new "
                "evidence in its reason. Keep the original account and its provenance. Consider whether the "
                "new interpretation changes a goal or motivation. Leave room for uncertainty."
            )
        if request["event"]["kind"] != "incoming":
            guidance += (
                " Take a concrete feasible step on a goal when the opportunity fits. Use action for work done now "
                "and plans with a scene timestamp for a later step. If resting, waiting, or changing course better "
                "serves the character, choose that. Private work can proceed with an empty outward response."
            )
        request["goal_guidance"] = guidance + (
            " Use scene_time and the dated evidence to judge whether priorities have changed since earlier events; "
            "trust its elapsed and how_long_it_felt readings over your own duration arithmetic. "
            "Use goal_events for goal choices and progress. Use motivation_events when experience changes a "
            "motivation's strength, reason, or status: each entry maps a motivation ID to an object with a "
            "required non-empty \"evidence\" string plus at least one change field — \"reason\" (non-empty text), "
            "\"strength\" (integer 0..100), or \"status\" — and no other keys. Base changes on what the character experienced."
        )
    if request["event"]["kind"] == "plan":
        follow_up = []
        if request["event"].get("activity_due"):
            follow_up.append(
                "For this due activity, return complete, extend, or interrupt for the same activity ID. "
                "Scheduled sleep completes by default when the decision omits activity. Record the stopping "
                "point in outcome."
            )
            due_activity = request.get("activity") or {}
            if due_activity.get("state") == "sleeping":
                follow_up.append(
                    "The sleeping body describes the interval that just ended. Process this due event "
                    "on this turn. Completing it wakes the character."
                )
                if request.get("waking_dream"):
                    follow_up.append(
                        "Use waking_dream only if the character wakes on this turn. "
                        "Keep it private while extending sleep."
                    )
            effects = due_activity.get("data", {}).get("effects", {})
            if effects.get("food_intake"):
                follow_up.append("Completing this meal applies the stored food intake. Record what was eaten in outcome.")
        if request["event"].get("topic"):
            follow_up.append(
                "Use the forecast for the planned action in situational_expectations. If the action happened, "
                "report what happened in outcome and the experienced benefit and cost in experience. "
                "Schedule another plan when there is a specific reason to return to it."
            )
        if follow_up:
            request["goal_guidance"] = " ".join([request.get("goal_guidance", ""), *follow_up]).strip()
    if request["event"]["kind"] != "incoming":
        activity = request.get("activity") or {}
        recorded_bodily_activity = request["event"].get("activity_due") and (
            activity.get("state") == "sleeping" or "food_intake" in activity.get("data", {}).get("effects", {})
        )
        body_guidance = "Follow the standing body-feedback rules in static_guidance.body_feedback."
        if recorded_bodily_activity:
            body_guidance = (
                "The record can supply body_check for a completed scheduled meal or sleep without new body observations. "
                "For any other decision, include body_check with ate and slept booleans and sensation none or felt. "
                "Report any new bodily effects in experience.stimulus."
            )
        request["goal_guidance"] = " ".join(filter(None, (request.get("goal_guidance"), body_guidance)))
    if request.get("behavior_context"):
        request["goal_guidance"] = " ".join(filter(None, (request.get("goal_guidance"), (
            "Use behavior_context as a list of possibilities. Choose by the character's feelings, priorities, and "
            "circumstances. You may decline, defer, interrupt, revise your judgment, or do nothing. Respect a prior "
            "refusal on the same request until circumstances change or you actually choose to revise it. Weight any "
            "irritation or warmth toward a person by behavior_context.relational_context: a close, safe bond "
            "tempers annoyance, a strained one can sharpen it. When the "
            "event has a request_id, use behavior.request_choice to accept, refuse, defer, or withdraw explicitly. "
            "Use behavior.choice with select, continue, interrupt, refuse, defer, withdraw, propose, or inactive. "
            "For select, give a branch ID. Start and finish timed actions with the existing activity contract. "
            "To contact someone independently, select contact with a recipient ID and the intended public message "
            "in behavior.message. Keep motivation in behavior.reason. Wait for delivery or a real response "
            "before reporting any interpersonal outcome. To save a discovered possibility, give behavior.discovery "
            "with id, parent, description, and an optional existing simulated capability."
        ))))
    if any(memory.get("kind") == "episode" for memory in request.get("recalled_memories", ())):
        gist = "Treat approximate recollections as approximate. Leave uncertain wording and details open."
        if request["event"]["kind"] == "incoming":
            request["reply_guidance"]["stance"] += " " + gist
        else:
            request["goal_guidance"] += " " + gist
    if "depiction" in request["event"]:
        request["app_render"] = intimacy_render(request, profile, adult_partners)
        request["event"]["depiction"] = request["app_render"]["depiction"]
    guidance = expression_guidance(request["tick"]["psychosomatic_snapshot"], request["event"].get("medium"),
                                   has_speaker=request["event"].get("kind") == "incoming")
    if guidance:
        request["expression_guidance"] = guidance
    return request


def host_cognitive_regime(body):
    """Packet label for the circuit. The stored snapshot keeps deliberative|reactive."""
    body = body or {}
    regime = body.get("cognitive_regime") or "deliberative"
    band = body.get("pressure_band")
    if golem_voice.pressure_is_acute(body):
        return "reactive"
    if golem_voice.pressure_is_constrained(body):
        return "constrained_deliberative"
    if band == "open":
        return "deliberative" if regime != "reactive" else regime
    return regime


def _secondary_goals(goals):
    if not isinstance(goals, dict):
        return None
    active = []
    for goal_id, goal in goals.items():
        status = goal.get("status", "active") if isinstance(goal, dict) else "active"
        if status not in ("completed", "abandoned"):
            active.append(goal_id)
    if len(active) < 2:
        return None
    return {
        "primary": active[0],
        "weight": 0.35,
        "secondary": [{"id": goal_id, "weight": 0.35} for goal_id in active[1:]],
    }


def _active_hard_bans(request, context):
    """Only the lines that bind this turn, each one a whole instruction.

    Codes like concession_blocked asked a small model to know a convention
    and handed it a phrase to say in the same breath. A sentence carries
    the obligation by itself, which matters most for the age line: that
    one has to stay unambiguous, not merely present.
    """
    bans = ["Never let machinery, field names, clinical labels, or system jargon "
            "into what you say or think on the page. Use ordinary language for what you choose to express."]
    # The card's own lines aren't copied here. They already ship once in
    # the identity/voice material, and must_respect.fields names that
    # material as mandatory, so a second copy would only make the packet
    # longer without making the obligation any clearer.
    rules = []
    if "tick" in request:
        rules = (request["tick"].get("golem_meta") or {}).get("triggered_rules") or []
    if "ADULT_GATE:RESTRICTED" in rules:
        bans.append("Sexual content is not permitted here, without exception: the "
                    "person you're portraying isn't established as an adult for this "
                    "scene. Keep everything non-sexual, including implication.")
    body = {}
    if "tick" in request:
        body = request["tick"]["psychosomatic_snapshot"].get("autonomic_state") or {}
    regime = host_cognitive_regime(body) if body else None
    if regime == "reactive":
        bans.append("Don't concede calmly or perform even-handed debate. Your body is "
                    "too wound up for either, and pure logic won't talk it down in "
                    "this moment.")
        bans.append("Keep spoken words brief and raw, or say nothing. A composed, "
                    "multi-paragraph speech isn't something your body could produce "
                    "right now.")
    return bans

# Identifiers the machinery arbitrates on. They stay in the stored snapshot,
# telemetry, and residue table, because hosts and tests genuinely depend on
# them there. They don't reach the packet a model renders from: at small-model
# size an identifier like a drive name is a very speakable phrase, and she
# doesn't know the Gate she stands before or that she carries a Remnant.
# Absence does that work better than an instruction not to say them.
_FALLBACK_DRIVE_PLAIN = {
    "broadcast_entertainment_control": "One pull is toward keeping the broadcast shaped and entertaining.",
    "warm_presence_and_intake": "One pull is toward warmth, presence, and taking something in.",
    "self_protection": "One pull is toward protecting yourself from what is landing.",
}
_MACHINERY_IMPULSES = {
    "no_realm_pull_claimed", "reframe_and_deflect", "lean_in_and_steer",
    "none", "freeze", "brace",
}


def _plain_drive(drive, *, dormant=False):
    """A drive as the model may see it: the pull in plain words and its weight."""
    plain = drive.get("plain") or _FALLBACK_DRIVE_PLAIN.get(drive.get("drive_name"), "")
    if not plain and str(drive.get("drive_name", "")).endswith("_containment"):
        plain = "One pull is toward containing what this pressure stirs up."
    if not plain and str(drive.get("drive_name", "")).startswith("defend_"):
        plain = "One pull is toward defending the place this actually lands."
    item = {"plain": plain, "salience": drive.get("salience")}
    # Band weights crown the stored winner with 1.0. On a dormant turn that
    # would present a winner through the back door, so they don't ship.
    if "band_weight" in drive and not dormant:
        item["how_much_it_weighs_now"] = drive["band_weight"]
    return item


def _model_psychology(psychology):
    """The pressures, in words a person could live inside.

    Rob took the stricter reading of his seventh ruling: Realm and mode
    don't reach the model packet as structure either. She doesn't know
    the Gate she stands before and she doesn't know she carries a
    Remnant, so handing the model a classification and then asking an
    agency note to talk it out of using the classification was doing the
    work backwards. The plain pressures carry the psychology by
    themselves.

    This is a whitelist with plain names, not a blacklist, because a key
    called looping is a label even when its contents are plain, and a new
    internal field shouldn't ship by accident. Realm, mode, bias state,
    and impulse identifiers stay in the stored snapshot, where
    arbitration, telemetry, and hosts that genuinely depend on them can
    read them. Quiet keeps its substance too: the internal transition
    list becomes a plain sentence saying neither thing has happened.
    """
    model = {}
    fields = (
        ("agency_note", "how_to_hold_this"),
        ("lens", "where_attention_goes_first"),
        ("core_struggle", "what_stays_hard"),
        ("selection_remainder", "what_wasnt_selected"),
        ("pressure", "pressure"),
        ("quiet_state", "this_quiet"),
    )
    for internal, plain in fields:
        if psychology.get(internal):
            model[plain] = psychology[internal]
    protection = _plain_defense(psychology.get("defense_posture"))
    if protection:
        # Only when it's actually up. On a quiet turn nothing is being
        # defended against, and naming a habit then would invite her to
        # perform it.
        model["how_you_protect_yourself_right_now"] = protection
    if psychology.get("available_transitions"):
        model["if_something_starts"] = (
            "Pressure could rise, or something could open up. Neither has "
            "happened, and this quiet doesn't owe either one.")
    if psychology.get("impulse_plain"):
        # On a quiet turn the internal meaning only repeats the quiet
        # sentence, so it doesn't ship twice.
        active = (
            ("meaning", "what_this_can_feel_like"),
            ("impulse_plain", "pull_in_front"),
            ("counter_impulse_plain", "pull_the_other_way"),
            ("outward", "how_it_can_look"),
            ("possible_signs", "things_that_might_show"),
            ("relief_in_the_loop", "relief_that_leaves_things_as_they_are"),
            ("relief_on_passage", "relief_of_the_other_kind"),
            ("relief_caution", "about_relief"),
            ("waiting_note", "about_waiting"),
            ("off_page_available_shape_pulls", "ways_this_pressure_can_come_out"),
            ("shapes_note", "about_these_ways"),
        )
        for internal, plain in active:
            if psychology.get(internal):
                model[plain] = psychology[internal]
    answering = psychology.get("answering") or {}
    if answering.get("side") in ("wound", "gift"):
        # Her card's name for it is hers and ships as written. The side
        # code isn't: she doesn't experience a side, she experiences an
        # old hurt close to the surface or something steadier in reach.
        name = answering.get("name")
        if answering["side"] == "wound":
            model["what_is_answering"] = (
                f"An old hurt is close to the surface in this moment"
                + (f", the one you know as {name}." if name else "."))
        else:
            model["what_is_answering"] = (
                f"Something steadier and more generous in you is in reach"
                + (f", the part you know as {name}." if name else "."))
    elif answering.get("side") == "none":
        model["what_is_answering"] = (
            "Neither an old hurt nor anything steadier is being called on. "
            "This moment is just itself.")
    latent = psychology.get("latent_activated")
    if isinstance(latent, dict) and latent.get("lens"):
        # A hit elsewhere colors attention without hijacking the turn.
        # The coloring is real psychology; its Realm number isn't.
        stirred = {"where_attention_also_goes": latent["lens"]}
        if latent.get("impulse_plain"):
            stirred["pull"] = latent["impulse_plain"]
        model["also_stirred"] = stirred
    return model


# Card configuration, not lived prose: active_focus and latent_anchors name
# Realms because the machinery parses them. The model gets what those routes
# actually do to attention, in plain words. Everything else in the anchor --
# wound, gift, voice, boundaries, pleasure sources -- is hers and ships as
# written, Realm language included if her life genuinely gave it to her.
_REALM_REF = re.compile(r"\bRealm[\s_]+(VIII|VII|III|II|IV|VI|IX|I|V|X)\b")


def _plain_route(key, weight=None):
    profile = (realm_psychology_catalog().get("realms") or {}).get(key)
    if not isinstance(profile, dict):
        return None
    route = {"where_attention_goes": profile.get("perceptual_lens", ""),
             "what_stays_hard": profile.get("core_struggle", "")}
    if weight is not None:
        route["weight"] = weight
    return route


def _route_key(value):
    """The Realm a configuration entry points at, or None for authored prose."""
    if isinstance(value, dict):
        raw = str(value.get("realm", ""))
        match = _REALM_REF.search(raw) or re.fullmatch(r"(VIII|VII|III|II|IV|VI|IX|I|V|X)", raw.strip())
        return match.group(1) if match else None
    if isinstance(value, str):
        match = _REALM_REF.search(value)
        if match:
            return match.group(1)
        names = {str(p.get("name", "")).casefold(): key
                 for key, p in (realm_psychology_catalog().get("realms") or {}).items()}
        return names.get(value.strip().casefold())
    return None


def _model_identity_anchor(anchor, *, psychology_present=True):
    if not isinstance(anchor, dict):
        return anchor
    model = {}
    for key, value in anchor.items():
        if key == "cognitive_bias":
            model["what_pressure_finds_in_you"] = value
        elif key == "cognitive_gift":
            model["what_steadies_you"] = value
        elif key == "defense_posture":
            protection = _plain_defense(value)
            if protection:
                model["how_you_tend_to_protect_yourself"] = protection
        elif key == "social_facade":
            face = _plain_facade(value)
            if face:
                model["face_people_usually_meet"] = face
        elif key == "voice":
            model["voice"] = _plain_voice_config(value)
        else:
            model[key] = value
    focus = model.pop("active_focus", None)
    if focus and not psychology_present:
        # The psychology block already carries this turn's attention and
        # pressures, so the focus would only duplicate them. With the
        # layer off, its substance still reaches the model, unlabeled.
        route = _plain_route(_route_key(focus) or "")
        if route:
            model["where_attention_tends_to_go"] = route
    routes = []
    for item in model.pop("latent_anchors", None) or []:
        key = _route_key(item)
        route = _plain_route(key, item.get("weight") if isinstance(item, dict) else None) if key else None
        # An entry the machinery can't parse is authored prose, not
        # configuration. It stays as written.
        routes.append(route or item)
    if routes:
        model["other_routes_you_know"] = routes
    return model


_RESIDUE_MACHINERY = ("winning_drive", "realm", "realm_name", "mode", "bias_state",
                      "active_focus", "latent_activated", "impulse", "drive_name",
                      "arbitration", "regime", "pressure_band", "cognitive_regime",
                      "arbitration_status", "defense_posture", "social_facade",
                      "facade_type", "active_mode", "relevance")


def _model_residue(residue):
    """Residue may surface turns later, so telemetry stored beside it
    mustn't ride back into a later model packet. Telemetry assignments go;
    what she chose, her reasons, and the consequence are hers and stay."""
    if not isinstance(residue, dict):
        return residue
    clean = {key: value for key, value in residue.items()
             if key not in _RESIDUE_MACHINERY}
    available = clean.get("available_because")
    if isinstance(available, str):
        assignments = "|".join(_RESIDUE_MACHINERY)
        clean["available_because"] = re.sub(
            rf"\b(?:{assignments})=[^;]*;?\s*", "", available).strip(" ;")
        if not clean["available_because"]:
            # Telemetry was all it held. An empty reason is honest; a
            # manufactured one wouldn't be.
            clean.pop("available_because")
    # Resolve also files the decision's own codes beside her words
    # ("behavior select", "activity start overnight", a blocked status).
    # Her words stay exactly as she chose them; the filing becomes what
    # actually happened.
    chosen = clean.get("chosen")
    if isinstance(chosen, str):
        clean["chosen"] = re.sub(
            r"\bbehavior (select|continue|interrupt|refuse|defer|withdraw|propose|inactive)\b",
            lambda m: _DELIVERY_PLAIN.get(m.group(1), m.group(1)), chosen)
    consequence = clean.get("consequence")
    if isinstance(consequence, str):
        consequence = re.sub(
            r"\bactivity (start|complete|extend|interrupt|resume)\s*([A-Za-z0-9_.:-]*)",
            lambda m: {"start": "you started", "complete": "you finished",
                       "extend": "you gave more time to", "interrupt": "you interrupted",
                       "resume": "you picked back up"}[m.group(1)]
            + (f" {m.group(2)}" if m.group(2) else " an activity"), consequence)
        clean["consequence"] = consequence.replace(
            "blocked; body and goals unchanged",
            "It couldn't happen, so your body and goals stayed as they were")
    return clean


# --- The rest of the label species (Rob, 2026-12-21: "Pull the remaining
# label species too") -------------------------------------------------------
#
# Realm and mode went first, but they were never the whole population. A
# defense called brace_stonewall, a thinking circuit called
# constrained_deliberative, a ban called concession_blocked: at 4B size
# every one of those is a phrase she could plausibly say out loud, and none
# of them is something a person knows about herself from inside. What she
# knows is that she's bracing, that thinking has narrowed, that a calm
# concession isn't in her right now.
#
# So the projection translates lived substance and drops pure machinery,
# and it does both here, in the one path that builds a model packet. The
# stored snapshot, the residue table, and operator surfaces keep every
# identifier, because arbitration, telemetry, and hosts genuinely depend
# on them there. Three kinds of thing stay as they are, deliberately:
# numbers her body measured, prose she or her card authored, and the IDs
# and field names her decision has to echo back (event, activity, branch,
# and goal IDs; the output contract in the guidance). Those aren't
# classifications of her, and renaming them would break the reply path
# rather than protect her voice.

_DEFENSE_PLAIN = {
    "intellectualize": "When something lands, you tend to move it into your head and take it apart there, where it can't touch you directly.",
    "fawn_placate": "When something lands, you tend to smooth the other person first, agreeing and soothing before you've checked what you actually think.",
    "deflect_banter": "When something lands, you tend to turn it aside with humor, keeping the room light enough that nothing has to be faced yet.",
    "cold_withdrawal": "When something lands, you tend to go cool and step back inside yourself, giving people less of you to reach.",
    "preemptive_strike": "When something lands, you tend to strike first, before anyone else can get their blow in.",
    "brace_stonewall": "When something lands, you tend to brace and go still behind your own wall, letting it break against you rather than answering it.",
}

_FACADE_PLAIN = {
    "cool_politeness": "People usually meet a cool politeness from you, correct and a little distant, whatever is happening underneath.",
    "cheerful_competence": "People usually meet cheerful competence from you, capable and bright, whatever it costs to keep up.",
    "aloof_neutrality": "People usually meet an aloof neutrality from you, as if very little could reach you either way.",
    "cool_professional_detachment": "People usually meet a cool professional detachment from you, all business and no visible seams.",
}


def _words(identifier):
    return str(identifier).replace("_", " ").replace("-", " ").strip()


def _plain_defense(value):
    """Her habitual protection as behavior, or None when none is up."""
    if not isinstance(value, str) or value in ("", "none"):
        return None
    return _DEFENSE_PLAIN.get(value) or (
        f"When something lands, you tend to {_words(value)}.")


def _plain_facade(value):
    if not isinstance(value, str) or not value.strip() or value == "none":
        return None
    return _FACADE_PLAIN.get(value) or (
        f"People usually meet {_words(value)} from you, whatever is happening underneath.")


def _plain_mask(mask):
    """The face she keeps on, what it's costing, and where it shows.

    Strain is a number her body earned, so it stays a number. The fracture
    tell is already measured body cues, so it stays as written; "none" is
    the absence of a tell, and absence says that better.
    """
    if not isinstance(mask, dict) or not mask:
        return {}
    plain = {}
    face = _plain_facade(mask.get("facade_type"))
    if face:
        plain["face_people_usually_meet"] = face
    if isinstance(mask.get("mask_strain"), (int, float)):
        plain["effort_it_is_taking"] = mask["mask_strain"]
    if "mask_fracture" in mask:
        plain["it_is_slipping"] = bool(mask["mask_fracture"])
    tell = mask.get("fracture_tell")
    if isinstance(tell, str) and tell and tell != "none":
        plain["where_it_shows"] = tell.replace("_", " ")
    return plain


_STATUS_PLAIN = {
    "dominant": "You tend to hold the upper hand with this person, and both of you know it.",
    "yielding": "You tend to give ground with this person, more often than you'd like to admit.",
    "equals": "You meet this person as equals; neither of you has to win the room.",
    "deference": "You defer to this person, checking their weather before you settle your own.",
}
_MOMENTUM_PLAIN = {
    "building": "This bond is still being built, and recent contact has been adding to it.",
    "deepening": "This bond has been deepening; you're more known to each other than you were.",
    "stable": "This bond is steady just now, neither growing nor wearing away.",
    "eroding": "This bond has been wearing away, a little at a time.",
    "brittle": "This bond feels brittle; it holds, but it wouldn't take much.",
    "suspended": "This bond is suspended, neither ended nor alive in the ordinary way.",
    "fractured": "This bond has cracked, and the crack is part of every contact now.",
}


def _plain_bond(vector):
    """Relational numbers stay; the stance and the direction get sentences."""
    if not isinstance(vector, dict):
        return vector
    plain = {key: value for key, value in vector.items()
             if key not in ("status_dynamic", "relational_momentum")}
    if vector.get("status_dynamic") in _STATUS_PLAIN:
        plain["how_you_stand_with_each_other"] = _STATUS_PLAIN[vector["status_dynamic"]]
    if vector.get("relational_momentum") in _MOMENTUM_PLAIN:
        plain["where_this_bond_is_going"] = _MOMENTUM_PLAIN[vector["relational_momentum"]]
    return plain


_THINKING_PLAIN = {
    "deliberative": ("Thinking has its usual room. You can weigh things, hold more than "
                     "one pull at once, and choose at your own pace."),
    "constrained_deliberative": (
        "Pressure has narrowed your thinking. The strongest pull carries more weight, "
        "and you are still the one choosing."),
    "reactive": (
        "Your body has taken the lead. Deliberation, calm debate, and concession aren't "
        "available right now; what comes out comes as reflex, bluntness, or silence, and "
        "reasoning with yourself won't talk your body down in this moment."),
}


def _plain_thinking(body):
    """One sentence for the circuit and the pressure band together.

    They were two labels for one lived fact, and the second only ever
    repeated the first in coarser words.
    """
    return _THINKING_PLAIN.get(host_cognitive_regime(body))


def _plain_pulls_sit(snapshot):
    """What arbitration did, said the way it feels from inside."""
    if (snapshot.get("psychology") or {}).get("mode") == "dormant":
        return ("No pull is claiming you right now. The quiet doesn't owe a winner, "
                "and whatever you do with it is yours to choose.")
    status = (snapshot.get("priority_arbitration") or {}).get("arbitration_status")
    return {
        "arbitrated": "One pull is in front, and the others are still on the table.",
        "constrained_deliberative": (
            "One pull is in front. The others haven't gone anywhere, but pressure "
            "has made them weigh less than they usually would."),
        "bypassed_reactive": (
            "Your body moved before any pull could be weighed. The pulls are still "
            "yours to look at later; they didn't get a vote in this moment."),
        "impulse_override": (
            "A sudden urge has moved in front of the slower pulls. It's strong, and "
            "it's still yours to follow or refuse."),
    }.get(status)


_EVENT_PLAIN = {
    "incoming": "Someone has spoken to you, and this turn answers them.",
    "idle": "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.",
    "plan": "Something you planned has come due.",
    "world": "Something has happened around you.",
    "daylight": "A note has been left for you in daylight, disclosing something done on your behalf.",
}
_RESPONSE_PLAIN = {
    "accepted": "They accepted what you reached out with.",
    "declined": "They declined what you reached out with.",
    "deferred": "They put off what you reached out with; it isn't a no, and it isn't a yes.",
    "withdrawn": "What you reached out with was withdrawn.",
}


def _plain_event(scene):
    """The scene, with the turn's kind said plainly.

    Unknown fields stay. Hosts put real scene detail here, and a whitelist
    would silently eat it. The IDs stay too, because the decision has to
    name this event and any request or activity it answers. What goes is
    the machinery around them: the kind code, the timer that fired, and
    the depiction ceiling, which arrives as a plain instruction instead.
    """
    plain = {}
    for key, value in scene.items():
        if key in ("kind", "trigger", "depiction"):
            continue
        if key == "scene_characters":
            plain["who_is_in_the_scene"] = value
        elif key == "interpersonal_response":
            plain["how_they_answered_you"] = _RESPONSE_PLAIN.get(value, value)
        elif key == "activity_due":
            plain["activity_that_came_due"] = value
        elif key == "world_result":
            plain["observed_world_change"] = _plain_world_result(value)
        else:
            plain[key] = value
    kind = scene.get("kind")
    if scene.get("world_result"):
        plain["what_this_turn_is"] = "The host has reported what happened to something you started."
    elif scene.get("trigger") == "behavior_timer":
        # The timer is machinery, but the moment it creates isn't. A host
        # that branched on the trigger can branch on this sentence, which
        # the contract documents exactly.
        plain["what_this_turn_is"] = (
            "This is your own time, and a moment has come to decide whether you "
            "want to do anything with it. Doing nothing is a real choice.")
    elif kind:
        plain["what_this_turn_is"] = _EVENT_PLAIN.get(
            kind, f"This turn is {_words(kind)}.")
    return plain


_DELIVERY_PLAIN = {
    "pending": "It's waiting to be sent.",
    "in_flight": "It's on its way; nobody knows yet whether it landed.",
    "sent": "It was sent.",
    "blocked": "It couldn't go out then, so nothing reached them.",
    "unavailable": "That wasn't available, so it didn't happen.",
    "failed": "Sending it failed.",
    "unknown": "Nobody knows whether it landed.",
    "withdrawn": "You withdrew it before it went anywhere.",
    "selected": "You chose it, and it was there to choose.",
    "completed": "It happened and it's finished.",
    "ongoing": "It's still underway.",
    "refuse": "You refused.",
    "defer": "You put it off.",
    "withdraw": "You withdrew.",
    "continue": "You kept going with what was already underway.",
    "interrupt": "You interrupted what was underway.",
    "propose": "You proposed something new.",
    "inactive": "You chose to do nothing with that moment.",
    "accept": "You accepted.",
}

_WORLD_OUTCOMES = {
    "tool_pending": "The action is waiting for the host.",
    "tool_in_flight": "An attempt is underway. Its result is unconfirmed.",
    "completed": "The host confirmed the action completed.",
    "unavailable": "The tool was unavailable. The action did not happen.",
    "blocked": "The action was blocked.",
    "failed": "The attempt failed.",
    "unknown": "The attempt's outcome is unknown.",
}


def _plain_recent(recent):
    """Past turns keep her words and lose their bookkeeping.

    A turn's status in the ledger isn't something she lived. What she
    lived is what happened, what she chose, and whether a message ever
    reached anyone, so those arrive as sentences.
    """
    plain_recent = []
    for entry in recent or []:
        if not isinstance(entry, dict):
            plain_recent.append(entry)
            continue
        plain = {}
        for key, value in entry.items():
            if key in ("kind", "status", "behavior_resolution", "behavior",
                       "interpersonal_response"):
                continue
            if key in ("action", "outcome") and _inactive_idle(
                entry.get("kind"), entry.get("behavior"), entry.get("behavior_resolution")
            ):
                continue  # An inactive turn's wording never echoes; see compact_recent_events.
            plain[key] = value
        if entry.get("kind"):
            plain["what_that_turn_was"] = _EVENT_PLAIN.get(
                entry["kind"], f"That turn was {_words(entry['kind'])}.")
        if entry.get("interpersonal_response"):
            plain["how_they_answered_you"] = _RESPONSE_PLAIN.get(
                entry["interpersonal_response"], entry["interpersonal_response"])
        behavior = entry.get("behavior") or {}
        if behavior.get("choice"):
            chose = _DELIVERY_PLAIN.get(behavior["choice"], _words(behavior["choice"]))
            if behavior["choice"] == "select" and behavior.get("branch"):
                chose = f"You chose to {_words(behavior['branch'])}."
            plain["what_you_chose"] = chose
            if behavior.get("reason"):
                plain["why_you_chose_it"] = behavior["reason"]
        resolution = entry.get("behavior_resolution") or {}
        outcome = resolution.get("delivery_status") or resolution.get("status")
        if resolution.get("action_id"):
            plain["how_it_came_out"] = _WORLD_OUTCOMES.get(outcome, _words(outcome))
            if resolution.get("result"):
                plain["observed_world_result"] = resolution["result"]
        elif outcome:
            plain["how_it_came_out"] = _DELIVERY_PLAIN.get(outcome, _words(outcome))
        for key in ("delivery_id", "acquired_branch"):
            if resolution.get(key):
                plain[key] = resolution[key]
        plain_recent.append(plain)
    return plain_recent


_MEMORY_PLAIN = {
    "detailed": "You remember this in detail, because it mattered.",
    "footnote": "This comes back as a fragment; something had to cue it.",
    "episode": "This is an approximate recollection. Leave uncertain wording and details open.",
    "dream": "This is something you dreamed, not something that happened.",
}


def _plain_memory(memory):
    if not isinstance(memory, dict):
        return memory
    plain = {key: value for key, value in memory.items()
             if key not in ("kind", "detail", "source")}
    if memory.get("kind") in _MEMORY_PLAIN:
        plain["how_it_comes_back"] = _MEMORY_PLAIN[memory["kind"]]
    if memory.get("detail") == "key_point":
        plain["what_survived"] = "The key point survived; the rest didn't, so don't invent it."
    return plain


def _plain_activity(activity):
    """What's underway, in the words she'd use for it.

    The ID and the kind stay, because completing or extending it means
    naming them. The ledger's status becomes where it stands, and the
    revision counters go entirely.
    """
    if not isinstance(activity, dict):
        return activity
    plain = {key: activity[key] for key in
             ("id", "kind", "started_at", "due_at", "duration_seconds", "data")
             if activity.get(key) not in (None, {})}
    state = activity.get("state")
    if state:
        plain["your_body_during_it"] = state  # awake, resting, sleeping: plain English
    status = activity.get("status")
    if status:
        plain["where_it_stands"] = {
            "active": "It's underway, and its time hasn't run out.",
            "due": "Its planned end has arrived, so this turn decides what becomes of it.",
            "completed": "It's finished.",
            "interrupted": "It was interrupted before its time ran out.",
        }.get(status, _words(status))
    return plain


def _plain_behavior(context):
    """Possibilities she can choose, without the taxonomy over them.

    Branch and contact IDs stay, because choosing one means naming it,
    and the IDs themselves are ordinary verbs. The disciplines those
    verbs were filed under (physiological, inactivity) are a filing
    system, not a life, and quiet isn't inactivity in the first place.
    """
    if not isinstance(context, dict):
        return context
    plain = dict(context)
    drives = plain.get("drives")
    if drives:
        boredom = drives["boredom"]
        plain["drives"] = {
            "boredom": {("how_strong" if key == "band" else key): value for key, value in boredom.items()},
            "curiosity": [
                {("how_strong" if key == "band" else key): value for key, value in target.items() if key != "source"}
                for target in drives["curiosity"]
            ],
        }
    if isinstance(plain.get("possibilities"), list):
        plain["possibilities"] = [
            {key: item[key] for key in ("id", "available") if key in item}
            if isinstance(item, dict) else item
            for item in plain["possibilities"]]
    if isinstance(plain.get("acquired"), list):
        plain["possibilities_you_discovered"] = [
            {key: item[key] for key in ("id", "description", "available") if key in item}
            if isinstance(item, dict) else item
            for item in plain.pop("acquired")]
    if isinstance(plain.get("recent_delivery"), list):
        deliveries = []
        for item in plain.pop("recent_delivery"):
            if not isinstance(item, dict):
                continue
            entry = {key: item[key] for key in ("id", "recipient") if key in item}
            if item.get("status"):
                entry["how_it_came_out"] = _DELIVERY_PLAIN.get(
                    item["status"], _words(item["status"]))
            deliveries.append(entry)
        plain["messages_you_recently_sent"] = deliveries
    previous = plain.pop("previous_judgment", None)
    if isinstance(previous, dict) and previous.get("choice"):
        plain["what_you_decided_about_this_before"] = (
            _DELIVERY_PLAIN.get(previous["choice"], _words(previous["choice"]))
            + " That decision stands until circumstances change or you actually revise it.")
    return plain


def _plain_world(world):
    plain = dict(world)
    if "results" in plain:
        plain["results"] = [_plain_world_result(entry) for entry in plain["results"]]
    return plain


def _plain_world_result(entry):
    return {"how_it_came_out": _WORLD_OUTCOMES[entry["status"]],
            **({"observed_world_result": entry["result"]} if entry.get("result") else {}),
            **({"what_you_expected": entry["initiative"].get("expected")}
               if (entry.get("initiative") or {}).get("expected") else {})}


_REGISTER_PLAIN = {
    "clinical": "clinical language",
    "systems_tech": "systems and engineering jargon",
    "corporate_ops": "corporate operations speak",
}
_STANCE_PLAIN = {
    "dominant": "You tend to take the lead in conversation and set its terms.",
    "yielding": "You tend to make room in conversation, sometimes more than you meant to.",
    "evasive": "You tend to slip sideways in conversation rather than be pinned down.",
    "counter-querying": "You tend to answer questions with better questions.",
    "counter_querying": "You tend to answer questions with better questions.",
    "directive": "You tend to be direct in conversation, saying what should happen next.",
    "buffering": "You tend to cushion conversation, softening what lands on other people.",
}
_VOICE_KEYS = {
    "syntactical_engine": "how_your_sentences_go",
    "verbal_defense": "how_your_voice_protects_you",
    "generative_stance": "when_you_feel_safe",
    "relational_verbal_shifts": "how_your_voice_changes_for_people",
    "hard_bans": "things_you_never_say",
    "max_words_reactive": "most_words_when_your_body_has_taken_the_lead",
    "lexicon_register_add": "extra_words_that_arent_yours",
    "lexicon_register_remove": "language_that_is_yours_after_all",
    "allowed_terms": "words_that_are_native_to_you",
    "signature_terms": "your_own_words",
    "comfort_terms": "how_you_comfort_people",
    "signature_tics": "habits_in_your_speech",
    "typical_words": "usual_length_of_a_turn_in_words",
    "sentence_style": "shape_of_your_sentences",
    "rules_enforced_at_resolve": "what_gets_a_reply_rejected",
}


def _plain_voice_config(voice):
    """Card voice configuration, with her authored prose untouched.

    Her baseline, her tics, and what she never says are hers and ship as
    written. The codes around them -- a register, a contractions setting,
    a word cap for a circuit she doesn't know she has -- are configuration
    the machinery parses, so they arrive as the instruction they mean.
    """
    if not isinstance(voice, dict):
        return voice
    plain = {}
    for key, value in voice.items():
        if key == "register" and isinstance(value, str):
            plain["how_you_usually_speak"] = {
                "plain": "Plain everyday speech.",
                "colloquial": "Ordinary spoken language, the way people actually talk.",
                "literary": "A literary way of speaking, chosen and a little formal on the page.",
                "formal": "Formal speech, careful about its manners.",
                "technical": "Technical speech comes naturally to you; it's your own ground.",
            }.get(value, value)
        elif key == "banned_registers" and isinstance(value, list):
            plain["language_that_isnt_yours"] = [
                _REGISTER_PLAIN.get(item, _words(item)) for item in value]
        elif key == "contractions":
            plain["contractions"] = {
                "prefer": "Use natural everyday contractions.",
                "never": "You don't use contractions when you speak.",
                "allow": "Contractions are yours to use or not.",
            }.get(value, value)
        elif key == "conversational_stance" and isinstance(value, str):
            plain["how_you_are_in_conversation"] = _STANCE_PLAIN.get(
                value.strip().lower(), value)
        elif key in ("lexicon_register_add",) and isinstance(value, dict):
            plain[_VOICE_KEYS[key]] = {_REGISTER_PLAIN.get(k, _words(k)): v
                                       for k, v in value.items()}
        elif key in ("lexicon_register_remove",) and isinstance(value, list):
            plain[_VOICE_KEYS[key]] = [_REGISTER_PLAIN.get(item, _words(item))
                                       for item in value]
        elif key == "lexicon" and isinstance(value, dict):
            lexicon = {}
            for inner, terms in value.items():
                if inner == "register_add" and isinstance(terms, dict):
                    lexicon["extra_words_that_arent_yours"] = {
                        _REGISTER_PLAIN.get(k, _words(k)): v for k, v in terms.items()}
                elif inner == "register_remove" and isinstance(terms, list):
                    lexicon["language_that_is_yours_after_all"] = [
                        _REGISTER_PLAIN.get(item, _words(item)) for item in terms]
                else:
                    lexicon[_VOICE_KEYS.get(inner, inner)] = terms
            plain["your_vocabulary"] = lexicon
        elif key == "cadence" and isinstance(value, dict):
            plain["your_cadence"] = {_VOICE_KEYS.get(k, k): v for k, v in value.items()}
        else:
            plain[_VOICE_KEYS.get(key, key)] = value
    return plain


def _plain_drift(drift):
    """Drift flags become the guidance they were always carrying.

    The flag names were the machinery's filing system for its own checks.
    What she needs is what to watch and the evidence for it.
    """
    if not isinstance(drift, dict):
        return drift
    notes = []
    for flag in drift.values():
        if not isinstance(flag, dict):
            continue
        note = {}
        if flag.get("guidance"):
            note["what_to_watch"] = flag["guidance"]
        for key, value in flag.items():
            if key not in ("guidance", "nominalization_rate"):
                note[key] = value
        notes.append(note)
    return notes


def _plain_voice_guidance(guidance):
    """How her voice sits now, without naming a mode for it.

    The stance cue already says the whole substance, including her card's
    own words for how she protects herself. The mode beside it only ever
    offered a small model a diagnosis to say out loud.
    """
    if not isinstance(guidance, dict):
        return guidance
    plain = {}
    for key, value in guidance.items():
        if key == "active_mode":
            continue
        elif key == "stance_cue":
            plain["how_your_voice_sits_right_now"] = value
        elif key == "target_shift":
            plain["how_your_voice_changes_for_this_person"] = value
        elif key == "somatic_speech_cue":
            plain["what_your_body_does_to_your_voice"] = value
        elif key == "drift_correction":
            plain["habits_to_watch"] = _plain_drift(value)
        elif key == "register_rule":
            plain["keeping_it_your_voice"] = value
        else:
            plain[key] = value
    return plain


_GOAL_PLAIN = {
    "active": "You're working on this.",
    "blocked": "Something is in the way of this, and it hasn't moved yet.",
    "dormant": "This is resting. You haven't given it up, and you aren't working on it.",
    "completed": "This is done.",
    "abandoned": "You let this go.",
}


def _plain_goals(goals):
    """Goals keep their IDs and their words; their status gets a sentence."""
    if not isinstance(goals, dict):
        return goals
    plain = {}
    for goal_id, goal in goals.items():
        if not isinstance(goal, dict):
            plain[goal_id] = goal
            continue
        entry = {}
        for key, value in goal.items():
            if key == "status":
                entry["where_it_stands"] = _GOAL_PLAIN.get(value, value)
            elif key == "horizon" and isinstance(value, str):
                entry["horizon"] = _words(value)
            else:
                entry[key] = value
        plain[goal_id] = entry
    return plain


def _plain_motivations(motivations):
    if not isinstance(motivations, dict):
        return motivations
    plain = {}
    for key, value in motivations.items():
        if isinstance(value, dict) and "status" in value:
            entry = {k: v for k, v in value.items() if k != "status"}
            entry["where_it_stands"] = {
                "active": "This still moves you.",
                "dormant": "This is quiet in you just now, not gone.",
                "abandoned": "This doesn't move you anymore.",
            }.get(value["status"], value["status"])
            plain[key] = entry
        else:
            plain[key] = value
    return plain


# The decision has to name a pressing need to defer it, so the name stays.
# "sleep" is the name resolve already accepts, and it's the one a person
# would use; sleep_debt is the ledger's word for the same tiredness.
_NEED_PLAIN = {"sleep_debt": "sleep"}


def _plain_pressing(pressing):
    if not isinstance(pressing, list):
        return pressing
    plain = []
    for item in pressing:
        if not isinstance(item, dict):
            plain.append(item)
            continue
        entry = {"need": _NEED_PLAIN.get(item.get("need"), item.get("need"))}
        if "level" in item:
            entry["level"] = item["level"]
        if item.get("cue"):
            entry["what_it_feels_like"] = item["cue"]
        if item.get("band"):
            entry["how_pressing"] = "Acute. Your body is insisting, even though the choice stays yours."
        plain.append(entry)
    return plain


def _plain_maintenance(needs):
    if not isinstance(needs, dict):
        return needs
    plain = {}
    for key, value in needs.items():
        if key in ("suggested_evaluation", "last_wake_event_id"):
            continue  # the pressing list already says a need is being felt
        elif key == "sleep_debt":
            plain["sleep_you_are_owed"] = value
        elif key == "pressing" and isinstance(value, list):
            plain["pressing"] = [_NEED_PLAIN.get(item, item) for item in value]
        else:
            plain[key] = value
    return plain


_SENSATION_PLAIN = {
    "physical_pleasure": "bodily pleasure",
    "sexual_pleasure": "sexual pleasure",
    "sexual_arousal": "sexual arousal",
    "physical_pain": "physical pain",
    "emotional_distress": "emotional distress",
    "social_comfort": "comfort from being near someone trusted",
    "playful_stimulation": "playful lightness",
    "visceral_comfort": "internal warmth",
    "tactile_contact": "being touched",
    "thermal_contact": "warmth or coolness on your skin",
    "musculoskeletal_soreness": "sore muscles",
    "ocular_fatigue": "tired eyes",
    "headache": "a headache",
}


def _plain_body_echo(echo):
    """What she reported feeling recently, named as a sensation.

    The field name was the decision contract's word for it. She already
    has the contract in the guidance; here she's remembering her own body.
    """
    if not isinstance(echo, list):
        return echo
    plain = []
    for item in echo:
        if not isinstance(item, dict):
            plain.append(item)
            continue
        entry = {"what_you_felt": _SENSATION_PLAIN.get(item.get("field"),
                                                       _words(item.get("field", "")))}
        for key in ("value", "at", "seconds_ago"):
            if key in item:
                entry[key] = item[key]
        if item.get("band"):
            entry["how_strong"] = item["band"]  # faint, present, strong
        plain.append(entry)
    return plain


def _plain_scene_time(scene_time):
    if not isinstance(scene_time, dict):
        return scene_time
    renames = {
        "since_last_incoming": "since_someone_last_spoke",
        "subjective_since_last_incoming": "how_long_that_felt",
        "subjective_elapsed": "how_long_it_felt",
        "now_local": "now_where_you_are",
        "local_weekday": "weekday",
        "local_date": "date",
        "local_time": "time",
    }
    # Raw seconds and the scale factor are machinery: Golem already humanized
    # the durations, and models misjudge raw numbers. They stay in the stored
    # request only.
    dropped = {"elapsed_seconds", "seconds_since_last_incoming", "time_scale"}
    plain = {}
    for key, value in scene_time.items():
        if key in dropped:
            continue
        if key == "previous_contact" and isinstance(value, dict):
            contact = {renames.get(k, k): v for k, v in value.items()
                       if k not in ("event_id", "elapsed_seconds")}
            plain["last_time_with_this_person"] = contact
        else:
            plain[renames.get(key, key)] = value
    return plain


def _plain_relationship_state(state):
    """Where the bond started and where it is; the drift rate is machinery."""
    if not isinstance(state, dict):
        return state
    plain = {}
    for key, value in state.items():
        if key in ("drift_per_day", "updated_at"):
            continue
        elif key == "baseline":
            plain["where_it_started"] = value
        elif key == "values":
            plain["where_it_is_now"] = value
        elif key == "card_context":
            plain["what_you_know_about_this_bond"] = value
        elif key == "target":
            plain["person"] = value
        else:
            plain[key] = value
    return plain


def _plain_sleep(value):
    return {"REM": "You're in the dreaming part of sleep.",
            "NREM": "You're in the quieter part of sleep, the part that doesn't dream much."
            }.get(value)


def _plain_dream_opportunity(offer):
    if not isinstance(offer, dict):
        return offer
    plain = {}
    for key, value in offer.items():
        if key == "stage":
            plain["where_you_are_in_sleep"] = _plain_sleep(value) or value
        elif key == "memory":
            plain["memory"] = _plain_memory(value)
        else:
            plain[key] = value
    return plain


def _plain_app_render(render):
    """The depiction ceiling as an instruction nobody can misread.

    A code like fade_to_black asks a small model to know a convention. A
    sentence doesn't, and this is the one place where vagueness would cost
    more than length.
    """
    if not isinstance(render, dict):
        return render
    plain = {"how_far_depiction_may_go": {
        "sfw": ("Keep everything non-sexual. No sexual description, no implied sexual "
                "activity, and no exceptions for this scene."),
        "fade_to_black": ("Intimacy may be present between consenting adults, but the "
                          "description stops before any sexual detail. Fade out, and "
                          "resume afterward."),
        "explicit": ("Every person in this scene is a verified adult, so sexual detail "
                     "is permitted where the scene and everyone in it genuinely choose "
                     "it. Permitted isn't owed, and consent is still chosen every time."),
    }.get(render.get("depiction"), render.get("depiction"))}
    if render.get("guide"):
        plain["guide"] = render["guide"]
    return plain


def _plain_conversation_intent(intent):
    """A conversational lean the body and the scene produced, in words."""
    if not isinstance(intent, dict):
        return intent
    brief = intent.get("delivery") == "brief"
    if intent.get("intent") == "decline":
        return ("You aren't willing to help with this. Decline it "
                + ("briefly; you don't have a long explanation in you right now."
                   if brief else "in your own time and your own words."))
    if intent.get("intent") == "push_back":
        what = {"boundary": "a boundary of yours is being pressed",
                "goal": "this runs against something you're working toward",
                "claim": "a claim here doesn't match what you believe"}.get(
                    intent.get("conflict"), "something here doesn't sit right")
        return (f"This matters because {what}. You can decide how to respond. "
                + ("Keep it brief; pressure doesn't leave room for a speech."
                   if brief else "Say it as fully as the moment warrants."))
    if intent.get("intent") == "ask":
        return (f"You're genuinely curious about {intent.get('topic')}, and you haven't "
                "asked this person about it recently. Ask if the moment fits.")
    return intent


def _plain_reading(reading):
    """A book arrives in passages, because that's how she reads it."""
    if not isinstance(reading, dict):
        return reading
    plain = {}
    for key, value in reading.items():
        if key == "chunk_index":
            plain["passage_number"] = value + 1 if isinstance(value, int) else value
        elif key == "chunks_total":
            plain["passages_in_all"] = value
        elif key == "next_chunk":
            plain["next_passage"] = value + 1 if isinstance(value, int) else value
        else:
            plain[key] = value
    return plain


def _plain_shelf(shelf):
    if not isinstance(shelf, dict):
        return shelf
    plain = dict(shelf)
    if isinstance(plain.get("books"), list):
        plain["books"] = [_plain_reading(book) for book in plain["books"]]
    return plain


def _plain_pattern(key, pattern):
    """A repeated habit, described rather than flagged."""
    if key == "recent_action_pattern":
        plain = {"what_to_watch": (
            "You've done much the same thing on several turns in a row. Repeat it "
            "only if you have a reason of your own; otherwise let the time go "
            "somewhere else, including nowhere.")}
        # repeated_action_pattern withholds the action text itself when
        # the streak is an inactive one (the wording is the echo), so
        # whatever arrives here as `action` is safe to name.
        if pattern.get("action"):
            plain["what_kept_happening"] = pattern["action"]
    else:
        cues = []
        if pattern.get("repeated_opener"):
            cues.append("Your recent replies have started the same way.")
        if pattern.get("echoing_user"):
            cues.append("You've echoed the other person's words back at them.")
        if pattern.get("repeated_voice_label"):
            cues.append("You've often described your voice outright. Let the words carry their own delivery, "
                        "and show another observable detail if it matters now.")
        plain = {"what_to_watch": " ".join(cues)}
        if pattern.get("opener"):
            plain["opening_that_kept_recurring"] = pattern["opener"]
    if pattern.get("consecutive_count"):
        plain["turns_in_a_row"] = pattern["consecutive_count"]
    return plain


def _leading_pull(snapshot):
    """The strongest pressure in plain words, or None on a dormant turn.

    Dormant claims no pull, and the drives sit at equal low salience there,
    so the stored winner is only a tie-break artifact. Presenting it would
    make the packet contradict itself in its own voice. The stored snapshot
    keeps the winner unchanged, which matters: band weights, telemetry, and
    residue read it, and body and next_history never did.
    """
    if (snapshot.get("psychology") or {}).get("mode") == "dormant":
        return None
    arbitration = snapshot.get("priority_arbitration") or {}
    if arbitration.get("arbitration_status") == "impulse_override":
        # The winner is a host-supplied urge in plain words, not a catalog drive.
        return (snapshot.get("affective_state") or {}).get("impulse") or None
    winner = arbitration.get("winning_drive")
    for drive in arbitration.get("competing_drives") or []:
        if drive.get("drive_name") == winner:
            return _plain_drive(drive)["plain"] or None
    return None



def build_packet_tiers(request, context):
    """Tier the compact packet so a host can drop load without dropping obligations.

    The tiers are an index, not a second packet. They carry the obligations
    that exist nowhere else, then name flat fields -- or exact parts of
    flat fields -- for everything the packet already says once. That
    matters most where a tier selects one item from a larger field: the
    relevant memory is named by index, and the optional tier names the
    remaining indexes, so dropping weak recall can't quietly take the
    important memory with it.

    A reference only works when the host trims the parsed packet by field.
    Cutting serialized JSON by position can lose an obligation and leave
    invalid JSON, and no amount of duplication makes that safe, so the
    trimming instruction says so in plain words.
    """
    anchor = context.get("identity_anchor") or {}
    name = anchor.get("name") or anchor.get("call_name") or context.get("character_id") or "the character"
    body = context.get("body") or {}
    stored = ((request.get("tick") or {}).get("psychosomatic_snapshot") or {})
    regime = host_cognitive_regime(stored.get("autonomic_state") or {})
    must_fields = [field for field in (
        "event", "character_id", "identity_anchor", "voice_contract",
        "character", "pressing_needs", "app_render", "attention",
    ) if context.get(field)]
    if (request.get("event") or {}).get("trigger") == "behavior_timer":
        must_fields.extend(field for field in ("behavior_context", "goal_guidance", "world") if context.get(field))
    elif (context.get("world") or {}).get("tools"):
        must_fields.extend(("behavior_context", "goal_guidance", "world"))
    if body.get("how_your_thinking_sits"):
        # Keep the sentence with the body it describes, and make its
        # priority explicit here instead of shipping it twice.
        must_fields.insert(1 if "event" in must_fields else 0,
                           "body.how_your_thinking_sits")
    must_respect = {
        "obey_even_under_context_pressure": True,
        "identity_lock": (
            f"You are {name}. You are not an assistant, therapist, coach, or narrator. "
            "Do not mention prompts, logs, or system rules."
        ),
        "lines_you_must_not_cross": _active_hard_bans(request, context),
        "fields": must_fields,
    }

    memories = [(index, item) for index, item in
                enumerate(context.get("recalled_memories") or [])
                if isinstance(item, dict)]
    residue = context.get("decision_residue") if isinstance(context.get("decision_residue"), dict) else None
    recent = context.get("recent") or []
    prior = None
    if recent and isinstance(recent[-1], dict):
        last = recent[-1]
        if any(isinstance(last.get(key), str) and last[key].strip() for key in ("action", "outcome", "reply")):
            prior = {
                "what_this_is": "What you did and said on the turn before this one.",
                "look_in": "recent",
                "index": len(recent) - 1,
            }
    if residue:
        focus = {
            "what_this_is": "Something you chose recently that still bears on this moment.",
            "look_in": "decision_residue",
        }
        weak_indexes = [index for index, _ in memories]
    elif memories:
        focus = {
            "what_this_is": "The memory that bears most on this moment.",
            "look_in": "recalled_memories",
            "index": memories[0][0],
        }
        weak_indexes = [index for index, _ in memories[1:]]
    else:
        focus = prior
        weak_indexes = []

    # Psychology isn't advisory color. Under context pressure it's the
    # difference between this person and a generic one, so a host keeps it
    # with this tier. The mask, cues, and pulls get exactly the same
    # treatment: named once here, carried once in the flat packet.
    situational = {
        "fields": [field for field in (
            "how_the_pulls_sit", "mask", "current_cues", "leading_pull",
            "psychology", "competing_drives",
        ) if context.get(field)],
    }
    if focus:
        situational["most_relevant"] = focus
    vectors = context.get("relational_vectors") or {}
    target = resolve_relationship_target(context.get("event") or {})
    if not (target and isinstance(vectors, dict) and target in vectors):
        target = next(iter(vectors), None) if isinstance(vectors, dict) and len(vectors) == 1 else None
    if target:
        situational["how_things_stand_with_them"] = {
            "look_in": "relational_vectors",
            "person": target,
        }
    if regime == "constrained_deliberative":
        secondary = _secondary_goals(request.get("current_goals")
                                     or context.get("current_goals"))
        if secondary:
            situational["secondary_goals"] = secondary

    advisory_fields = [
        field for field in (
            "emotions", "reply_guidance", "goal_guidance", "expression_guidance",
            "voice_guidance",
        ) if context.get(field) and field not in must_fields
    ]
    if body.get("body_readings"):
        advisory_fields.append("body.body_readings")
    advisory = {
        "may_be_left_out": True,
        "fields": advisory_fields,
    }
    if weak_indexes:
        advisory["weak_memories"] = {
            "look_in": "recalled_memories",
            "indexes": weak_indexes,
        }
    return {
        "must_respect": must_respect,
        "this_turn": situational,
        "optional": advisory,
        "how_to_trim_if_room_runs_short": (
            "Trim the parsed packet by whole fields or the exact field parts "
            "named here; never cut the serialized JSON by character or token "
            "position, since that can lose an obligation and leave invalid "
            "JSON. Leave out the optional fields and weak memories first, then "
            "this_turn detail only if room is still short. Never trim "
            "packet_tiers.must_respect itself or any field it names, including "
            "the event, identity and voice material, how her thinking sits, "
            "pressing needs and depiction limits; split "
            "fields may live in static_prefix. If mandatory material still "
            "won't fit, use a larger context or defer the turn."
        ),
    }

def decision_context(request):
    """Project the saved tick into the values a character needs for one decision."""
    tick = request["tick"]
    snapshot = tick["psychosomatic_snapshot"]
    affect = snapshot["affective_state"]
    body = snapshot["autonomic_state"]
    event = request["event"]
    # Keep transport context, including host-defined scene fields, outside the
    # physiological inputs. Some older hosts put the utterance in stimulus.text.
    scene = {key: value for key, value in event.items() if key != "stimulus"}
    stimulus = event.get("stimulus", {})
    if "text" in stimulus:
        scene.setdefault("text", stimulus["text"])
    if stimulus.get("caller_or_target"):
        scene.setdefault("person", stimulus["caller_or_target"])
    conversation = stimulus.get("conversation")
    if isinstance(conversation, dict) and conversation.get("open_topic"):
        # The conflict and willingness codes already became the turn's
        # conversational lean in plain words. The open topic is scene detail.
        scene.setdefault("open_topic", conversation["open_topic"])
    recent = request.get("recent", [])
    if recent and "event" in recent[0]:
        recent = compact_recent_events(recent, older_limit=120)
    # A pending request saved by an older runtime can already contain the note.
    stored_residue = request.get("decision_residue")
    if isinstance(stored_residue, dict) and any(
        isinstance(item, dict) and item.get("id") == stored_residue.get("event_id")
        and _inactive_idle(item.get("kind"), item.get("behavior"), item.get("behavior_resolution"))
        for item in recent
    ):
        request = {key: value for key, value in request.items() if key != "decision_residue"}
    emotions = affect.get("emotions")
    if emotions is None:  # Pending ticks from before concurrent emotions.
        emotions = {affect["primary_emotion"]: affect["emotional_intensity"]}
    # At-rest projection: a body value sent at its resting constant adds no
    # guidance a host can act on, so `0`, `false`, and `none` are omitted and
    # an absent field means the resting value. `activity` always names the
    # current activity. The full snapshot in the stored request is unchanged.
    body = {key: body[key] for key in (
        "cognitive_regime", "pressure_band", "involuntary_response", "stress", "arousal",
        "sexual_arousal", "lingering_arousal", "physical_pleasure", "sexual_pleasure",
        "social_comfort", "playful_stimulation", "visceral_comfort", "body_temperature",
        "musculoskeletal_soreness", "ocular_fatigue", "headache",
        "orgasm", "orgasm_recovery", "somatic_map", "somatic_telemetry", "emotional_distress", "activity", "sleep_stage",
        "physical_pain", "exertion", "cold_exposure", "heat_exposure", "noise_exposure", "bright_light_exposure",
        "cold_discomfort", "heat_discomfort", "noise_discomfort", "bright_light_discomfort",
    ) if key in body}
    context_body = {"activity": body["activity"]} if "activity" in body else {}
    # Numbers her body measured aren't labels, so the numeric channels keep
    # their names and their values exactly. The classifications around them
    # don't ship: the circuit and the pressure band become one sentence
    # about how thinking sits, a reflex becomes what her body did, and a
    # sleep stage becomes where she is in sleep.
    classified = {"cognitive_regime", "pressure_band", "involuntary_response",
                  "sleep_stage", "somatic_telemetry", "somatic_map"}
    for key, value in body.items():
        # body_temperature rests at 50 (thermal neutral), not 0.
        if (key != "activity" and key not in classified
                and value not in (0, False, None, "none", {})
                and not (key == "body_temperature" and value == 50)):
            context_body[key] = value
    if body.get("somatic_map"):
        # Golem picks the one sensation pressing hardest; the model only
        # decides whether to voice it. The full map stays in the stored request.
        best = max(
            ((intensity, region, sensation)
             for region, sensations in body["somatic_map"].items()
             for sensation, intensity in sensations.items()),
            default=None)
        if best:
            intensity, region, sensation = best
            band = cue_band(intensity)
            context_body["pressing_body_cue"] = (
                f"What presses on your body hardest right now: {sensation} in your {_words(region)}"
                + (f" — {band} ({intensity}/100)." if band else f" ({intensity}/100)."))
    if body.get("somatic_telemetry"):
        readings = {"hrv": "pulse_variation",
                    "peripheral_perfusion": "circulation_in_hands_and_feet",
                    "muscle_tension": "muscle_tension",
                    "postural_bracing": "bracing_in_your_posture",
                    "vocal_register": "where_your_voice_sits",
                    "register_shift": "how_far_your_voice_has_moved",
                    "energy_expenditure": "effort_your_body_is_spending"}
        context_body["body_readings"] = {
            readings.get(key, key): value
            for key, value in body["somatic_telemetry"].items()}
    thinking = _plain_thinking(snapshot["autonomic_state"])
    if thinking:
        context_body["how_your_thinking_sits"] = thinking
    if body.get("involuntary_response") in ("freeze", "brace"):
        context_body["what_your_body_did_on_its_own"] = (
            "It froze. Stillness arrived before any decision did, and words may "
            "come late or not at all."
            if body["involuntary_response"] == "freeze" else
            "It braced. Your shoulders and stance took the impact before you "
            "decided anything about it.")
    if body.get("sleep_stage"):
        context_body["where_you_are_in_sleep"] = _plain_sleep(body["sleep_stage"])
    context = {
        "event": _plain_event(scene), "at": request["at"], "emotions": emotions,
        "body": context_body,
        "current_cues": [cue.replace("_", " ") if isinstance(cue, str) else cue
                         for cue in tick.get("golem_meta", {}).get("emitted_cues", [])],
        "how_the_pulls_sit": _plain_pulls_sit(snapshot),
        "mask": _plain_mask(snapshot.get("social_mask", {})),
        **({"psychology": _model_psychology(snapshot["psychology"])}
           if snapshot.get("psychology") else {}),
        **({"competing_drives": [_plain_drive(
            drive, dormant=(snapshot.get("psychology") or {}).get("mode") == "dormant")
            for drive in snapshot["priority_arbitration"].get("competing_drives", [])]}
           # A single drive is already named by the leading pull, so the
           # list collapses; empty containers carry no decision information.
           if len(snapshot["priority_arbitration"].get("competing_drives", [])) > 1 else {}),
        "relational_vectors": {person: _plain_bond(vector) for person, vector
                               in (snapshot.get("relational_vectors") or {}).items()},
        "recent": _plain_recent(recent),
    }
    if "initiative" in affect:
        context["initiative"] = affect["initiative"]
    leading = _leading_pull(snapshot)
    if leading:
        context["leading_pull"] = leading
    # A host-supplied urge arrives in plain words and the model should see
    # it. Catalog and generic impulse identifiers shouldn't ship, and a
    # reactive body's involuntary response already sits in body.
    impulse = affect.get("impulse")
    if (isinstance(impulse, str) and impulse
            and impulse not in _MACHINERY_IMPULSES
            and impulse != (snapshot.get("psychology") or {}).get("impulse")
            and (snapshot.get("autonomic_state") or {}).get("cognitive_regime") != "reactive"):
        context["urge_plain"] = impulse
    for key in ("character_id", "identity_anchor", "voice_contract", "dialect", "current_goals", "motivations", "incentives", "world", "attention", "initiative_result", "static_guidance",
                "goal_guidance", "behavior_context", "scene_time", "motivation_evidence", "recalled_memories", "decision_residue", "learned", "reading", "reading_shelf", "activity", "maintenance_needs", "pressing_needs", "body_echo", "expectations",
                "notebook_page", "dream_opportunity", "waking_dream", "situational_expectations", "relationship_state", "reply_guidance", "expression_guidance", "voice_guidance", "app_render"):
        if request.get(key):
            # One sanitizing path. Every structure that can carry a
            # classification of her goes through its plain form here, and
            # anything not listed is authored prose, measured numbers, or
            # the output contract itself.
            transforms = {
                "decision_residue": _model_residue,
                "voice_contract": _plain_voice_config,
                "voice_guidance": _plain_voice_guidance,
                "current_goals": _plain_goals,
                "motivations": _plain_motivations,
                "behavior_context": _plain_behavior,
                "world": _plain_world,
                "scene_time": _plain_scene_time,
                "recalled_memories": lambda items: [_plain_memory(item) for item in items],
                "reading": _plain_reading,
                "reading_shelf": _plain_shelf,
                "activity": _plain_activity,
                "maintenance_needs": _plain_maintenance,
                "pressing_needs": _plain_pressing,
                "body_echo": _plain_body_echo,
                "dream_opportunity": _plain_dream_opportunity,
                "relationship_state": _plain_relationship_state,
                "app_render": _plain_app_render,
                "incentives": lambda items: {
                    name: ({"when_this_matters" if k == "trigger" else k: v
                            for k, v in item.items()}
                           if isinstance(item, dict) else item)
                    for name, item in items.items()} if isinstance(items, dict) else items,
            }
            if key == "identity_anchor":
                context[key] = _model_identity_anchor(
                    request[key], psychology_present=bool(snapshot.get("psychology")))
            elif key in transforms:
                context[key] = transforms[key](request[key])
            else:
                context[key] = request[key]
    if context.get("goal_guidance"):
        evidence = request.get("goal_evidence", {})
        current_evidence = {key: evidence[key] for key, goal in (request.get("current_goals") or {}).items()
                            if key in evidence and goal.get("status", "active") not in ("completed", "abandoned")}
        if current_evidence:
            context["goal_evidence"] = current_evidence
    # File paths for a card and a log aren't identity, and a model with no
    # anchor doesn't become a person by being handed a directory. The slug
    # is the only part that names anyone.
    if "identity_anchor" not in context and (request.get("character") or {}).get("slug"):
        context["character"] = request["character"]["slug"]
    if "conversation_intent" in tick:
        context["how_youre_leaning_in_this_conversation"] = _plain_conversation_intent(
            tick["conversation_intent"])
    guidance = request.get("behavior_guidance", {})
    for key in ("recent_action_pattern", "recent_reply_pattern"):
        pattern = guidance.get(key, {})
        if any(pattern.get(flag) for flag in ("repeated", "repeated_opener", "echoing_user", "repeated_voice_label")):
            context[key] = _plain_pattern(key, pattern)
    voice_drift = guidance.get("voice_drift")
    if isinstance(voice_drift, dict) and voice_drift:
        context["voice_drift"] = _plain_drift(voice_drift)
    if event.get("trigger") == "behavior_timer" and event["kind"] == "idle":
        guidance = [
            "In your own time, consider current needs, goals, activity, and behavior_context. "
            "Use behavior.choice=select with "
            "a branch ID, continue, interrupt, or defer. Consider listed interests and projects. "
            "If you choose to do nothing, return behavior.choice=inactive. A body check alone is incomplete.",
            "Use timed activity for sleep, meals, or ongoing work. Check available food and recent meals. "
            "Address pressing needs or give need_deferral. Record actual outcomes and experience.stimulus.",
            'Every decision must include body_check with ate and slept booleans and sensation "none" or "felt". '
            "Use the prepared IDs.",
            "To deliberately recall something private, give experience.stimulus.memory_cues for the next turn.",
        ]
        if context.get("current_goals") or context.get("motivations"):
            guidance.append("Record changes through goal_events or motivation_events when the experience warrants them.")
        if context.get("recalled_memories"):
            guidance.append(
                "Use relevant recall privately, including remembered images or sounds. Treat approximate recollections as approximate. "
                "Save a separate remember entry "
                "with the source ID and new evidence if an interpretation changes."
            )
        if context.get("dream_opportunity"):
            guidance.append("Use dream for any private dream and preserve sleep until an eligible wake.")
        if (context.get("behavior_context") or {}).get("drives"):
            guidance.append("Boredom and curiosity can inform your choice. You may leave a target open or choose to rest.")
        if any(contact["available"] for contact in (context.get("behavior_context") or {}).get("contacts", [])):
            guidance.append(
                "For authorized contact use behavior select with branch=contact, recipient and message. "
                "Wait for the actual delivery or response before recording an outcome."
            )
        context["goal_guidance"] = " ".join(guidance)
    if (context.get("world") or {}).get("tools"):
        context["goal_guidance"] = " ".join(filter(None, (
            context.get("goal_guidance"),
            "For an action using a world tool, select its branch and include behavior.tool_call with id and arguments. "
            "Wait for the host result before reporting progress.",
        )))
    if (context.get("behavior_context") or {}).get("opportunities"):
        context["goal_guidance"] = " ".join(filter(None, (
            context.get("goal_guidance"),
            "Consider whether a concrete step would serve something you want now. Weigh the possible gain, the cost, "
            "and what waiting might cost. You can take a small step, wait, keep doing what you were doing, or let it pass. "
            "If you choose a listed step, give its ID in behavior.opportunity and optionally describe what you expect "
            "with behavior.expectation benefit, cost, and wait_cost. Keep your own manner and respect the people involved.",
        )))
        relational_offers = [item for item in context["behavior_context"]["opportunities"]
                             if item.get("branch") == "contact"]
        if relational_offers:
            context["goal_guidance"] = " ".join(filter(None, (
                context.get("goal_guidance"),
                "A listed step may touch on someone you have feelings about — missing them, wanting them close, "
                "or something sitting wrong between you. Act on it only if it is genuinely yours to act on; "
                "the other person is free to answer or decline, and their bond with you sets what is welcome.",
            )))
    if request.get("initiative_result_confirmed"):
        context["goal_guidance"] = " ".join(filter(None, (
            context.get("goal_guidance"),
            "Consider how the actual outcome bears on what you wanted. If useful, record its experienced benefit and cost.",
        )))
    elif context.get("initiative_result") and event.get("activity_due"):
        context["goal_guidance"] = " ".join(filter(None, (
            context.get("goal_guidance"),
            "If you finish or interrupt the activity, you can record its experienced benefit and cost.",
        )))
    tiers = build_packet_tiers(request, context)
    # Obligations shouldn't sit at the far end of a packet a host may need
    # to shorten. Field trimming is still the contract, but putting the
    # tiers right after the event means the instruction is met before the
    # load it governs.
    ordered = {}
    for key in ("event", "at"):
        if key in context:
            ordered[key] = context.pop(key)
    ordered["packet_tiers"] = tiers
    ordered.update(context)
    return ordered


STATIC_PREFIX_KEYS = (
    "character_id",
    "identity_anchor",
    "voice_contract",
    "character",
    "dialect",
    "motivations",
    "incentives",
    "current_goals",
    "static_guidance",
)


def prompt_cache_split(request):
    """Partition a decision context into an immutable KV-cache prefix and per-turn suffix.

    ``static_prefix`` contains only slow-changing identity and configuration fields
    with no timestamps, body telemetry, or rolling history, so its serialized JSON
    and ``prefix_hash`` stay byte-identical across turns for LLM KV/prefix caching.
    ``dynamic_turn`` holds the compact per-turn state to send after the cached prefix.
    """
    context = decision_context(request) if "tick" in request else dict(request)
    static_prefix = {key: context[key] for key in STATIC_PREFIX_KEYS if key in context}
    dynamic_turn = {key: value for key, value in context.items() if key not in STATIC_PREFIX_KEYS}
    canonical_prefix = json.dumps(static_prefix, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    prefix_hash = hashlib.sha256(canonical_prefix.encode("utf-8")).hexdigest()
    return {
        "prefix_hash": prefix_hash,
        "static_prefix": static_prefix,
        "dynamic_turn": dynamic_turn,
    }
