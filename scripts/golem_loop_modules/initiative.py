"""Surface feasible next steps for wants the character already has."""

import json

from golem_loop_modules.decision_packet import PacketError
from golem_loop_modules.learning import contextual_forecast, scores, topic_key
from golem_loop_modules.projection import message_text
from golem_loop_modules.recall import content_terms, cue_occurs

# Match familiar action words when a simulated branch is available. Tool
# descriptions, shelf titles, and authorized recipient IDs supply other cues.
BRANCH_TERMS = {
    "write": {"write", "draft", "poem", "verse", "notebook"},
    "read": {"read", "book", "passage"},
    "learn": {"learn", "study", "practice"},
    "investigate": {"investigate", "research", "question"},
    "reflect": {"reflect", "ponder"},
    "draw": {"draw", "paint", "sketch"},
    "compose": {"compose", "music", "song"},
    "organize": {"organize", "sort", "tidy"},
    "rest": {"rest", "relax"},
}
READY_RESULTS = {"completed", "blocked", "unavailable", "failed"}
CONTACT_TERMS = {"share", "talk", "conversation", "message", "letter", "invite", "company", "together"}

# An intimate want is offered from the character's own state — attraction,
# sexual drive, or even boredom — not from how well they know the person.
# The act itself is gated separately: initiative.selected() blocks coerced
# or previously-refused approaches, and the recipient can always decline.
# Adult eligibility (canon_adult + age >= 18) is enforced upstream in Golem.


def _romantic_wants(request, context):
    """Wants drawn from felt emotion, bodily drive, and relational pull."""
    wants = []
    snapshot = request["tick"]["psychosomatic_snapshot"]
    emotions = snapshot.get("affective_state", {}).get("emotions", {}) or {}
    appraisal = snapshot.get("appraisal_effects", {}) or {}
    autonomic = snapshot.get("autonomic_state", {}) or {}
    relational = context.get("relational_context") or {}
    contacts = {item["id"]: item["available"] for item in context.get("contacts", [])}
    longing = max(emotions.get("longing", 0), emotions.get("loneliness", 0))
    jealousy = emotions.get("jealousy", 0)
    # Bodily sexual drive rides in the snapshot's endocrine/autonomic state.
    drive = max(autonomic.get("sexual_drive", 0),
                snapshot.get("endocrine_state", {}).get("testosterone", 0),
                snapshot.get("endocrine_state", {}).get("estradiol", 0))
    drives_boredom = (context.get("drives") or {}).get("boredom", {}).get("level", 0)
    for person, available in contacts.items():
        if not available:
            continue
        bond = relational.get(person) or {}
        attr_e = bond.get("attraction_emotional", 0)
        attr_p = bond.get("attraction_physical", 0)
        attraction = max(appraisal.get("attraction", 0), attr_e, attr_p)
        if longing >= 20:
            wants.append((f"contact:{person}:longing",
                          f"Reach out to {person} — you miss them and the ache is at {longing:.0f} out of 100."))
        if jealousy >= 20:
            wants.append((f"contact:{person}:jealousy",
                          f"Something about {person} is sitting wrong — jealousy is at {jealousy:.0f} out of 100."))
        # The character's own desire, whatever its source: appraisal attraction,
        # bodily drive, or plain boredom looking for company.
        desire = max(attraction, drive if attraction >= 20 else 0,
                     drives_boredom if attraction >= 20 else 0)
        if desire >= 40:
            wants.append((f"contact:{person}:intimate",
                          f"You want {person} — the pull is at {desire:.0f} out of 100. "
                          "You could reach out and see; they are free to say no."))
        elif attraction >= 25 and attr_e >= 40:
            wants.append((f"contact:{person}:romantic",
                          f"You are drawn to {person} — you could call, or tell them how you feel."))
    return wants


def prepare(config, request, outstanding):
    context = request.get("behavior_context")
    if not context or request["tick"]["next_history"]["activity"] == "sleeping":
        return

    wants = [
        (f"goal:{key}", goal["objective"])
        for key, goal in request.get("current_goals", {}).items()
        if goal.get("status", "active") == "active" and goal.get("objective")
    ]
    wants += [
        (f"motivation:{key}", motive["reason"])
        for key, motive in request.get("motivations", {}).items()
        if motive.get("status", "active") == "active" and motive.get("reason")
    ]
    wants += [(item["target"], item["label"]) for item in (context.get("drives") or {}).get("curiosity", [])
              if item["target"].startswith("book:") and item["band"] in {"present", "strong"}]
    wants += _romantic_wants(request, context)
    drives = context.get("drives") or {}
    boredom = drives.get("boredom") or {}
    if boredom.get("band") in {"present", "strong"}:
        level = boredom.get("level", 0)
        wants.append(("drive:boredom",
                      f"Ease the restlessness at {level:.0f} out of 100 — read, write, draw, play, or explore"))
    if not wants:
        return

    event = request["event"]
    world = request.get("world") or {}
    cues = content_terms(" ".join([message_text(event), *world.get("observations", [])]))
    focus = ((request.get("attention") or {}).get("current") or {}).get("id")
    available = {item["id"] for item in context["possibilities"] if item["available"]}
    contacts = [item["id"] for item in context["contacts"] if item["available"]]
    busy = {item["tool"] for item in outstanding}
    books = {f"book:{item['id']}": item for item in (request.get("reading_shelf") or {}).get("books", [])
             if not item["finished"]}
    options = []
    for want, label in wants:
        terms = content_terms(label)
        relevance = 4 * (want == focus) + len(terms & cues)
        candidates = []
        for tool in world.get("tools", []):
            description = content_terms(f"{tool['branch']} {tool['description']}")
            if tool["id"] not in busy and terms & description:
                candidates.append((3 + len(terms & description), {
                    "branch": tool["branch"], "tool": tool["id"], "step": tool["description"],
                }))
        if "read" in available and want in books:
            book = books[want]
            candidates.append((3, {"branch": "read", "book": book["id"], "step": f"Read from {book['title']}."}))
        for contact in contacts:
            if want.startswith("contact:") and want.split(":")[1] == contact:
                # A want aimed at a specific person always offers that channel.
                candidates.append((4, {"branch": "contact", "recipient": contact,
                                       "step": label[:240]}))
            elif terms & CONTACT_TERMS and cue_occurs(contact.casefold(), label.casefold()):
                candidates.append((3, {"branch": "contact", "recipient": contact,
                                       "step": f"You could reach out to {contact} through an available channel."}))
        for branch, words in BRANCH_TERMS.items():
            if branch in available and terms & words:
                candidates.append((1 + len(words & cues),
                                   {"branch": branch, "step": f"Take a small step through {branch}."}))
        if candidates:
            rank, option = max(candidates, key=lambda item: item[0])
            options.append((relevance + rank, {"want": want, "what_you_want": label[:240], **option}))

    if not options:
        return
    selected = sorted(options, key=lambda item: item[0], reverse=True)[:2]
    opportunities = []
    for index, (_, option) in enumerate(selected, 1):
        topic = _topic(option)
        prior = contextual_forecast(config, topic, dimensions(option), request["at"])
        if prior is not None:
            option["from_similar_experiences"] = prior
        opportunities.append({"id": f"opportunity:{index}", **option})
    context["opportunities"] = opportunities


def _topic(option):
    where = option.get("recipient") or option.get("tool") or option.get("book") or ""
    return topic_key(f"initiative:{option['want']}:{option['branch']}:{where}")


def dimensions(option):
    return {"situation": option["branch"], "context": {
        key: option[key] for key in ("want", "tool", "book", "recipient") if key in option
    }}


def selected(request, choice, decision):
    if choice is None or ("opportunity" not in choice and "expectation" not in choice):
        return None
    if choice["choice"] != "select" or not isinstance(choice.get("opportunity"), str):
        raise PacketError("Link an expectation to an opportunity you are choosing to pursue")
    option = next((item for item in request["behavior_context"].get("opportunities", [])
                   if item["id"] == choice["opportunity"]), None)
    selected_tool = (choice.get("tool_call") or {}).get("id") if isinstance(choice.get("tool_call"), dict) else None
    if (not option or option["branch"] != choice["branch"] or option.get("recipient") != choice.get("recipient")
            or option.get("tool") != selected_tool):
        raise PacketError("Use a prepared opportunity that matches the selected action")
    if option.get("want", "").endswith(":intimate"):
        # Hard gate: an intimate approach is never pursued into a scene that
        # carries threat, or toward a recipient who has already refused or
        # withdrawn a similar approach. The recipient's answer is final.
        stimulus = request.get("event", {}).get("stimulus", {}) or {}
        threat = stimulus.get("threat_level", 0)
        if not isinstance(threat, (int, float)):
            threat = 0
        if threat >= 60:
            raise PacketError("An intimate step cannot be pursued while threat is present; "
                              "consent under pressure is not consent")
        prior = request["behavior_context"].get("previous_judgment") or {}
        if prior.get("choice") in ("refuse", "withdraw"):
            raise PacketError("That person already declined or withdrew a similar approach; "
                              "respect it unless circumstances genuinely change")
    if option.get("book"):
        activity = decision.get("activity") or request.get("activity") or {}
        data = activity.get("data")
        if not isinstance(data, dict) or data.get("book") != option["book"]:
            raise PacketError("Start or continue the book named by the selected opportunity")
    record = {key: option[key] for key in ("want", "what_you_want", "branch", "step", "tool", "book", "recipient")
              if key in option}
    if "expectation" in choice:
        prediction = choice["expectation"]
        if not isinstance(prediction, dict) or prediction.keys() - {"benefit", "cost", "wait_cost"}:
            raise PacketError("Give expected benefit and cost and optionally the cost of waiting")
        try:
            record["expected"] = scores(prediction)
        except ValueError as error:
            raise PacketError(str(error)) from error
        if "wait_cost" in prediction:
            value = prediction["wait_cost"]
            if type(value) is not int or not 0 <= value <= 100:
                raise PacketError("Expected cost of waiting must be an integer from 0 to 100")
            record["expected"]["wait_cost"] = value
    return record


def result(db, event, activity=None):
    world = event.get("world_result") or {}
    if world.get("initiative"):
        return {**world["initiative"], "what_happened": world.get("result") or world["status"]}, world["status"] in READY_RESULTS
    if event.get("related_delivery_id"):
        row = db.execute("""SELECT json_extract(e.request, '$.behavior_resolution.initiative')
            FROM behavior_delivery AS d JOIN events AS e ON d.event_id=e.id WHERE d.id=?""",
                         (event["related_delivery_id"],)).fetchone()
        if row and row[0]:
            response = event.get("interpersonal_response")
            return {**json.loads(row[0]), "what_happened": {
                "accepted": "They accepted.", "declined": "They declined.",
                "deferred": "They put it off.", "withdrawn": "The request was withdrawn.",
            }.get(response, "A reply arrived.")}, True
    if event.get("activity_due") and activity and activity["id"] == event["activity_due"]:
        row = db.execute("SELECT json_extract(request, '$.behavior_resolution.initiative') FROM events WHERE id=?",
                         (activity["start_event_id"],)).fetchone()
        if row and row[0]:
            return {**json.loads(row[0]), "what_happened": "The planned time for the activity has ended."}, False
    return None, False


def assessment_topic(option):
    return _topic(option)
