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
from golem_loop_modules.db import character_database  # noqa: E402
from golem_psychology import realm_psychology_catalog  # noqa: E402


HUNGER_GUIDANCE = (
    "Treat low hunger as background state. Bring it into speech or action only if it is salient to the "
    "current scene or fits an independent reason to eat. Use current_cues for what the character feels. "
    "A maintenance evaluation is a reason to consider the need in context. Check available food and "
    "recent meals before choosing another one."
)
BODY_FEEDBACK_GUIDANCE = (
    "Before sending the decision, check what actually happened to the character's body this turn. "
    "Report food eaten in experience.stimulus.food_intake unless a timed activity already applies it. "
    "If the character chooses to fall asleep now, start an activity with state=sleeping and duration_seconds. "
    "Report new bodily sensations in experience.stimulus, using physical_pleasure for pleasant sensations, "
    "sexual_pleasure for a confirmed adult's distinctly felt sexual enjoyment, and somatic_map for localized "
    "observations. Non-sexual comfort has its own channels: social_comfort (being held or reassured), "
    "playful_stimulation (tickling, light play), and visceral_comfort (warmth from food or drink); none of "
    "them raise sexual arousal. Localized touch uses tactile_contact, a contact event can carry "
    "thermal_contact as a signed delta (-100 to 100), and physical strain uses musculoskeletal_soreness, "
    "ocular_fatigue, or headache. Use senses for direct sight, hearing, smell, taste, and touch observations. "
    "Choose scores from what the character experienced. Omit body input on a turn with no new "
    "bodily effect. Send these fields even when the character has no outward reply. Every decision must "
    "include body_check: {\"ate\": true or false, \"slept\": true or false, \"sensation\": \"none\" or \"felt\"} "
    "- asserted from what actually happened to the character's body this turn, even when all negative. "
    "Resolve rejects a decision without it."
)
VOICE_DISCIPLINE_GUIDANCE = (
    "Return character presentation as separate choices in presentation: does (observable action, optional), "
    "feels (visible emotion or bodily tell, optional), and says (spoken words, optional). Do not format or "
    "combine these into reply text; deterministic runtime code renders them. Keep private feelings in the "
    "structured decision rather than presentation. Translate Golem body and telemetry fields into lived plain "
    "speech; never echo field names, clinical psychology labels, or systems/corporate jargon in spoken dialogue. "
    "Obey voice_contract and voice_guidance "
    "(active verbal mode, target shift, register, forbidden openers/phrases, contractions, and reactive brevity). "
    "Resolve rejects rendered replies with off-page/Golem terminology, banned dialogue markers, markdown/bracketed tells, "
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
        for key in (("reply",) if blocked else ("action", "outcome", "reply")):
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
        action = (entry.get("decision") or {}).get("action") or ""
        normalized = re.sub(r"\W+", " ", action.casefold()).strip()
        if normalized:
            actions.append((normalized, (entry.get("event") or {}).get("kind")))
    if len(actions) < 2:
        return {"repeated": False, "consecutive_count": 0}

    def pattern_key(item):
        action, kind = item
        if kind == "idle" and re.search(r"\b(?:notebook|journal)\b", action):
            return "idle notebook activity"
        return action

    latest = pattern_key(actions[-1])
    count = 1
    for item in reversed(actions[:-1]):
        if pattern_key(item) != latest:
            break
        count += 1
    return {"repeated": count >= 2, "consecutive_count": count,
            **({"action": latest} if count >= 2 else {})}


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


def expression_guidance(snapshot, medium=None):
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
    elif bond.get("emotional_safety", 0) < 35:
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
        elif bond.get("emotional_safety", 0) < 35:
            cue = "Keep private details off the page if the character would answer only the practical question."
        else:
            cue = "In text, a specific remembered detail or a second question can carry interest when it fits."
    elif medium == "voice":
        if telemetry["energy_expenditure"] >= 40 or telemetry["register_shift"] >= 56:
            cue = "On a voice call, breath may break a phrase early or shift its pitch."
        else:
            cue = "On a voice call, use a pause, a change of subject, or an unhurried reply if it fits."
    if not bond.get("emotional_safety"):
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
    if body.get("pressure_band") == "constrained" or (
        body.get("cognitive_regime") != "reactive"
        and not body.get("autonomic_surge")
        and ((body.get("stress") or 0) >= 40 or (body.get("arousal") or 0) >= 40)
        and body.get("pressure_band") != "open"
    ):
        cue += (
            " Constrained deliberation: do not concede, keep the spoken reply short, and use at most "
            "two optional marked lines. Secondary goals stay visible but weigh less than the strongest pressure."
        )
    return (cue + " Choose at most one salient bodily tell, or leave it private. Use only cues the listener "
            "could perceive. Decide what the character would say or leave "
            "unsaid. For welcome flirting or affection, let a particular action carry the subtext. "
            "Use a pet name only when established for this speaker and listener. "
            "Choose any intimate action from the character’s values, commitments and present willingness "
            "with the specific people involved. Each participant's willingness must be established in the scene. "
            "A bodily response alone establishes neither intent nor consent.")


def intimacy_render(request, profile):
    """Resolve a host's depiction ceiling using only card identities and ages."""
    fallback = {"depiction": "sfw"}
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
        module = "Framework/Mechanics/erotica.md"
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
    owner, profile = connection.execute(
        "SELECT json_extract(data,'$.character_id'), json_extract(data,'$.profile') FROM runtime WHERE id=1"
    ).fetchone()
    if owner:
        snapshot_id = request["tick"]["psychosomatic_snapshot"]["character_id"]
        if snapshot_id != owner:
            raise ValueError("Pending tick belongs to a different character")
        request["character_id"] = owner
    if profile:
        directory = Path(connection.execute("PRAGMA database_list").fetchone()["file"]).parent
        request["character"] = {"card": str(directory / "character.yaml"),
                                "log": str(directory / "character_log.yaml"), "slug": None}
    if request["event"]["kind"] == "incoming":
        request["reply_guidance"] = {
            "stance": (
                "What does the speaker claim, and what does the character already believe or know? "
                "Acknowledge the speaker's experience in character. Agree where it fits, keep any "
                "difference, and revise a belief only as far as the new evidence warrants. "
                + HUNGER_GUIDANCE + " " + BODY_FEEDBACK_GUIDANCE + " " + VOICE_DISCIPLINE_GUIDANCE
            ),
            "disclosure": (
                "What has this listener actually heard or witnessed? Treat host_notes and recalled "
                "memories as private. Check remembered details against the card and established events. "
                "Choose what this character has reason to reveal to this listener now. A memory may "
                "affect the reply while every identifying detail stays private."
            ),
        }
        request["reply_guidance"]["relationship"] = (
            "Use the established kind of bond, including relationship_state.card_context when present, "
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
        if request.get("scene_time", {}).get("previous_contact"):
            request["reply_guidance"]["continuity"] = (
                "Use scene_time.previous_contact to judge the pause with this person: elapsed is the plain "
                "reading of the gap and subjective_elapsed is how long it likely felt given the character's "
                "state (time_scale). Reassess what is happening now and how the character would return to "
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
        request["event"].setdefault("context", "Time has passed without a new incoming event.")
    if snapshot["autonomic_state"].get("activity") != "sleeping" and (
        idle or request.get("current_goals") or request.get("motivations")
    ):
        guidance = (
            "Choose how to spend this turn using current_goals, motivations, incentives, and past progress. "
            "Weigh competing commitments, the current opportunity, and what the body can do. "
            "A relationship or request can matter while another obligation takes priority."
        )
        if idle:
            guidance += " " + HUNGER_GUIDANCE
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
            "trust its elapsed/subjective_elapsed readings over your own duration arithmetic. "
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
        body_guidance = BODY_FEEDBACK_GUIDANCE
        if recorded_bodily_activity:
            body_guidance = (
                "Golem can supply body_check for a completed scheduled meal or sleep without new body observations. "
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
        gist = "Treat recalled episodes as approximate recollections. Leave uncertain wording and details open."
        if request["event"]["kind"] == "incoming":
            request["reply_guidance"]["stance"] += " " + gist
        else:
            request["goal_guidance"] += " " + gist
    if "depiction" in request["event"]:
        request["app_render"] = intimacy_render(request, profile)
        request["event"]["depiction"] = request["app_render"]["depiction"]
    guidance = expression_guidance(request["tick"]["psychosomatic_snapshot"], request["event"].get("medium"))
    if guidance:
        request["expression_guidance"] = guidance
    return request


def host_cognitive_regime(body):
    """Packet label for the circuit. The stored snapshot keeps deliberative|reactive."""
    body = body or {}
    regime = body.get("cognitive_regime") or "deliberative"
    band = body.get("pressure_band")
    if regime == "reactive" or band == "reactive":
        return "reactive"
    if band == "constrained":
        return "constrained_deliberative"
    if band == "open":
        return "deliberative" if regime != "reactive" else regime
    if regime == "deliberative" and not body.get("autonomic_surge") and (
        (body.get("stress") or 0) >= 40 or (body.get("arousal") or 0) >= 40
    ):
        return "constrained_deliberative"
    return regime


def _memory_brief(memory):
    if not isinstance(memory, dict):
        return None
    brief = {key: memory[key] for key in ("id", "kind", "summary", "at") if memory.get(key)}
    summary = brief.get("summary")
    if isinstance(summary, str) and len(summary) > 180:
        brief["summary"] = summary[:179].rstrip() + "…"
    return brief or None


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
    """Only bans that bind this turn, not the catalog of every possible ban."""
    bans = ["no_system_jargon"]
    contract = context.get("voice_contract") or {}
    anchor_voice = (context.get("identity_anchor") or {}).get("voice") or {}
    authored = contract.get("hard_bans") or anchor_voice.get("hard_bans") or []
    if isinstance(authored, list):
        for item in authored:
            if isinstance(item, str) and item.strip() and item.strip() not in bans:
                bans.append(item.strip())
    rules = []
    if "tick" in request:
        rules = (request["tick"].get("golem_meta") or {}).get("triggered_rules") or []
    if "ADULT_GATE:RESTRICTED" in rules:
        bans.append("age_gate")
    body = {}
    if "tick" in request:
        body = request["tick"]["psychosomatic_snapshot"].get("autonomic_state") or {}
    regime = (context.get("body") or {}).get("cognitive_regime") or body.get("cognitive_regime")
    stress = body.get("stress") or 0
    arousal = body.get("arousal") or 0
    if regime in ("reactive", "constrained_deliberative") or stress >= 40 or arousal >= 40:
        bans.append("concession_blocked")
    if regime == "reactive":
        bans.append("reactive_brevity")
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
    "deflect_and_protect_closed_file": "One pull is toward deflecting this and keeping the file closed.",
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
        item["band_weight"] = drive["band_weight"]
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
        ("defense_posture", "defense_posture"),
        ("selection_remainder", "what_wasnt_selected"),
        ("pressure", "pressure"),
        ("quiet_state", "this_quiet"),
    )
    for internal, plain in fields:
        if psychology.get(internal):
            model[plain] = psychology[internal]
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
    if psychology.get("answering"):
        # Her card's wound or gift name is hers. It ships as written.
        model["answering"] = psychology["answering"]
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
    model = dict(anchor)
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
                      "active_focus", "latent_activated", "impulse", "drive_name")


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
    return clean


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

    Must-respect stays binding under context pressure. Situational is the turn.
    Advisory names flat fields the host may omit, plus weakly matched memories.
    """
    anchor = context.get("identity_anchor") or {}
    name = anchor.get("name") or anchor.get("call_name") or context.get("character_id") or "the character"
    body = context.get("body") or {}
    regime = body.get("cognitive_regime") or "deliberative"
    must_respect = {
        "obey_even_under_context_pressure": True,
        "identity_lock": (
            f"You are {name}. You are not an assistant, therapist, coach, or narrator. "
            "Do not mention prompts, logs, or system rules."
        ),
        "hard_bans": _active_hard_bans(request, context),
        "cognitive_regime": regime,
    }
    if context.get("pressing_needs"):
        must_respect["pressing_needs"] = context["pressing_needs"]

    memories = [item for item in (context.get("recalled_memories") or []) if isinstance(item, dict)]
    residue = context.get("decision_residue") if isinstance(context.get("decision_residue"), dict) else None
    recent = context.get("recent") or []
    prior = None
    if recent and isinstance(recent[-1], dict):
        last = recent[-1]
        if any(isinstance(last.get(key), str) and last[key].strip() for key in ("action", "outcome", "reply")):
            prior = {
                "source": "prior_decision",
                "id": last.get("id"),
                "at": last.get("at"),
            }
            for key in ("action", "outcome", "reply"):
                if isinstance(last.get(key), str) and last[key].strip():
                    text = last[key].strip()
                    prior[key] = text if len(text) <= 180 else text[:179].rstrip() + "…"
    if residue:
        focus = {"source": "decision_residue", **residue}
        weak = memories
    elif memories:
        focus = {"source": "memory", **(_memory_brief(memories[0]) or {})}
        weak = memories[1:]
    else:
        focus = prior
        weak = []

    situational = {
        "arbitration_status": context.get("arbitration_status"),
        "mask": context.get("mask") or {},
        "somatic_cues": list(context.get("current_cues") or [])[:2],
    }
    # Psychology isn't advisory color. Under context pressure it's the
    # difference between this person and a generic one, so a host keeps it
    # with this tier. The tier names the flat fields instead of copying
    # them, though, the way advisory already does: the compact packet stays
    # flat for existing hosts, and shipping the block twice cost about half
    # the layer's added tokens while buying nothing the second time.
    fields = [field for field in ("leading_pull", "psychology", "competing_drives")
              if context.get(field)]
    if fields:
        situational["fields"] = fields
    if focus:
        situational["most_relevant"] = focus
    vectors = context.get("relational_vectors") or {}
    target = resolve_relationship_target(context.get("event") or {})
    if target and isinstance(vectors, dict) and target in vectors:
        situational["relational_stance"] = {"target": target, "vector": vectors[target]}
    elif isinstance(vectors, dict) and len(vectors) == 1:
        stance_target, vector = next(iter(vectors.items()))
        situational["relational_stance"] = {"target": stance_target, "vector": vector}
    if regime == "constrained_deliberative":
        voice = anchor.get("voice") if isinstance(anchor.get("voice"), dict) else {}
        cap = voice.get("max_words_reactive")
        if type(cap) is not int or cap < 1:
            contract_cap = (context.get("voice_contract") or {}).get("max_words_reactive")
            cap = contract_cap if type(contract_cap) is int and contract_cap >= 1 else 120
        situational["constraints"] = {
            "concession": "blocked",
            "max_spoken_words": max(cap + 20, min(180, int(cap * 1.5))),
            "max_optional_marked_lines": 2,
            "secondary_goal_weight": 0.35,
        }
        secondary = _secondary_goals(context.get("current_goals"))
        if secondary:
            situational["secondary_goals"] = secondary

    advisory_fields = [
        field for field in (
            "emotions", "reply_guidance", "goal_guidance", "expression_guidance",
            "voice_guidance", "recalled_memories",
        ) if context.get(field)
    ]
    if body.get("somatic_telemetry"):
        advisory_fields.append("body.somatic_telemetry")
    weak_memories = [brief for brief in (_memory_brief(item) for item in weak[:3]) if brief]
    advisory = {
        "may_drop": True,
        "fields": advisory_fields,
    }
    if weak_memories:
        advisory["weak_memories"] = weak_memories
    return {
        "must_respect": must_respect,
        "situational": situational,
        "advisory": advisory,
        "drop_order": ["advisory", "situational"],
        "instruction": (
            "Must-respect is mandatory even under context pressure. "
            "Keep situational, including the flat fields it names, when you can. "
            "Advisory fields may be dropped."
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
    for key in ("text", "caller_or_target", "conversation"):
        if key in stimulus:
            scene.setdefault(key, stimulus[key])
    recent = request.get("recent", [])
    if recent and "event" in recent[0]:
        recent = compact_recent_events(recent, older_limit=120)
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
    for key, value in body.items():
        # body_temperature rests at 50 (thermal neutral), not 0.
        if key != "activity" and value not in (0, False, None, "none", {}) and not (key == "body_temperature" and value == 50):
            context_body[key] = value
    labeled_regime = host_cognitive_regime(snapshot["autonomic_state"])
    if labeled_regime != "deliberative" or "cognitive_regime" in context_body:
        context_body["cognitive_regime"] = labeled_regime
    context = {
        "event": scene, "at": request["at"], "emotions": emotions,
        "body": context_body,
        "current_cues": tick.get("golem_meta", {}).get("emitted_cues", []),
        "arbitration_status": ("no_pull_claimed"
                               if (snapshot.get("psychology") or {}).get("mode") == "dormant"
                               else snapshot["priority_arbitration"]["arbitration_status"]),
        "mask": snapshot.get("social_mask", {}),
        **({"psychology": _model_psychology(snapshot["psychology"])}
           if snapshot.get("psychology") else {}),
        "competing_drives": [_plain_drive(
            drive, dormant=(snapshot.get("psychology") or {}).get("mode") == "dormant")
            for drive in snapshot["priority_arbitration"].get("competing_drives", [])],
        "relational_vectors": snapshot.get("relational_vectors", {}),
        "recent": recent,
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
    for key in ("character_id", "identity_anchor", "voice_contract", "dialect", "current_goals", "motivations", "incentives",
                "goal_guidance", "behavior_context", "scene_time", "motivation_evidence", "recalled_memories", "decision_residue", "learned", "reading", "reading_shelf", "activity", "maintenance_needs", "pressing_needs", "body_echo", "expectations",
                "notebook_page", "dream_opportunity", "waking_dream", "situational_expectations", "relationship_state", "reply_guidance", "expression_guidance", "voice_guidance", "app_render"):
        if request.get(key):
            if key == "decision_residue":
                context[key] = _model_residue(request[key])
            elif key == "identity_anchor":
                context[key] = _model_identity_anchor(
                    request[key], psychology_present=bool(snapshot.get("psychology")))
            else:
                context[key] = request[key]
    if context.get("goal_guidance"):
        evidence = request.get("goal_evidence", {})
        current_evidence = {key: evidence[key] for key, goal in (request.get("current_goals") or {}).items()
                            if key in evidence and goal.get("status", "active") not in ("completed", "abandoned")}
        if current_evidence:
            context["goal_evidence"] = current_evidence
    if "identity_anchor" not in context:
        context["character"] = request["character"]
    if "conversation_intent" in tick:
        context["conversation_intent"] = tick["conversation_intent"]
    guidance = request.get("behavior_guidance", {})
    for key in ("recent_action_pattern", "recent_reply_pattern"):
        pattern = guidance.get(key, {})
        if any(pattern.get(flag) for flag in ("repeated", "repeated_opener", "echoing_user")):
            context[key] = pattern
    voice_drift = guidance.get("voice_drift")
    if isinstance(voice_drift, dict) and voice_drift:
        context["voice_drift"] = voice_drift
    if event.get("trigger") == "behavior_timer" and event["kind"] == "idle":
        guidance = [
            "Use current needs, goals, activity, and behavior_context. Use behavior.choice=select with "
            "a branch ID, continue, interrupt, defer, or choose inactive. Consider listed interests and projects. "
            "Doing nothing is valid.",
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
                "Use relevant recall privately, including remembered images or sounds. Treat episodes as approximate. "
                "Save a separate remember entry "
                "with the source ID and new evidence if an interpretation changes."
            )
        if context.get("dream_opportunity"):
            guidance.append("Use dream for any private dream and preserve sleep until an eligible wake.")
        if any(contact["available"] for contact in (context.get("behavior_context") or {}).get("contacts", [])):
            guidance.append(
                "For authorized contact use behavior select with branch=contact, recipient and message. "
                "Wait for the actual delivery or response before recording an outcome."
            )
        context["goal_guidance"] = " ".join(guidance)
    context["packet_tiers"] = build_packet_tiers(request, context)
    return context


STATIC_PREFIX_KEYS = (
    "character_id",
    "identity_anchor",
    "voice_contract",
    "character",
    "dialect",
    "motivations",
    "incentives",
    "current_goals",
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
