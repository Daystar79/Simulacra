"""One shared foreground focus per character. Work and feelings live separately."""

from golem_loop_modules.decision_packet import PacketError

GUIDANCE = (
    "You can attend to one thing at a time. Keep your focus by omitting focus, "
    "send one listed ID to redirect it, or send null to let it go. "
    "Changing focus does not stop the other things you are doing."
)
SENSE_LABELS = {"sight": "What you see", "hearing": "What you hear", "touch": "What you feel against your skin",
                "smell": "What you smell", "taste": "What you taste"}


def _activity_target(activity):
    return {"id": f"activity:{activity['id']}", "label": activity["kind"].replace("_", " ")}


def prepare(config, request, actions=()):
    tick = request["tick"]
    if tick["next_history"]["activity"] == "sleeping":
        config.pop("foreground_focus", None)
        return

    options = {}
    current = config.get("foreground_focus")
    body = tick["psychosomatic_snapshot"]["autonomic_state"]
    meta = tick["golem_meta"]
    if request.get("activity"):
        item = _activity_target(request["activity"])
        options[item["id"]] = item
    for perception in meta.get("senses", {}):
        key = f"body:{perception}"
        options[key] = {"id": key, "label": SENSE_LABELS[perception]}
    if body.get("physical_pain", 0) >= 5:
        options["body:pain"] = {"id": "body:pain", "label": "Physical pain"}
    if body.get("involuntary_response") in {"freeze", "brace"}:
        options["body:reflex"] = {"id": "body:reflex", "label": "Your body's protective reflex"}

    event = request["event"]
    event_labels = {"incoming": "The person who spoke", "world": "What changed around you",
                    "plan": "The commitment that came due", "daylight": "The note left for you"}
    if event["kind"] in event_labels:
        key = f"event:{event['id']}"
        options[key] = {"id": key, "label": event_labels[event["kind"]]}
    result = event.get("world_result")
    for action in [*actions, *([result] if result else [])]:
        key = f"tool:{action['action_id']}"
        options[key] = {"id": key, "label": f"Work with {action['tool']}"}
    for key, goal in request.get("current_goals", {}).items():
        if goal.get("status", "active") == "active" and goal.get("objective"):
            options[f"goal:{key}"] = {"id": f"goal:{key}", "label": goal["objective"][:180]}
    for target in request.get("behavior_context", {}).get("drives", {}).get("curiosity", []):
        options.setdefault(target["target"], {"id": target["target"], "label": target["label"][:180]})

    if current and current["id"] not in options:
        if current["id"].startswith(("body:", "activity:", "goal:", "book:")):
            config.pop("foreground_focus")
            current = None
        else:
            options[current["id"]] = {"id": current["id"], "label": current["label"]}

    capture = meta.get("attention_capture")
    shifted = bool(capture and (not current or capture["id"] != current["id"]))
    if capture:
        options[capture["id"]] = capture
    if shifted:
        config["foreground_focus"] = {**capture, "since": request["at"]}
    current_after = config.get("foreground_focus")
    if options or current_after:
        preferred = [options[current_after["id"]]] if current_after else []
        attention = {"current": current_after,
                     "available": [*preferred, *(item for item in options.values() if item not in preferred)][:24],
                     "guidance": GUIDANCE}
        if shifted:
            attention["what_drew_your_attention"] = capture["label"]
            if current:
                attention["what_you_were_attending_to"] = current["label"]
        request["attention"] = attention


def reading_has_attention(request, decision):
    if request.get("attention_after_body_tick"):
        return False
    current = (request.get("attention", {}).get("current") or {}).get("id")
    if current is None and "focus" not in decision:
        return True  # Existing readers can resolve passages without selecting a focus.
    return decision.get("focus", current) in (
        f"activity:{request['activity']['id']}", f"book:{request['reading']['book']}",
    )


def resolve(config, request, decision, active):
    """Apply the character's selection once, or a bodily event reported after preparation."""
    current = config.get("foreground_focus")
    target = current
    if "focus" in decision:
        requested = decision["focus"]
        if requested is None:
            target = None
        else:
            choices = (request.get("attention") or {}).get("available", [])
            target = next((item for item in choices if item["id"] == requested), None)
            # Starting an activity and attending to it can be the same decision.
            if active and requested == f"activity:{active['id']}":
                target = _activity_target(active)
            if target is None:
                raise PacketError("Use one focus ID from attention.available, the activity you started, or null")
            if requested.startswith("activity:") and (not active or target["id"] != f"activity:{active['id']}"):
                raise PacketError("Choose a focus that is still available after the activity change")
    elif current and current["id"].startswith("activity:") and (not active or current["id"] != f"activity:{active['id']}"):
        target = None

    if request.get("attention_after_body_tick"):
        target = request["attention_after_body_tick"]
    if config["history"].get("activity") == "sleeping":
        target = None

    if target is None:
        config.pop("foreground_focus", None)
        return current is not None
    if current and current["id"] == target["id"]:
        return False
    config["foreground_focus"] = {**target, "since": request["at"]}
    return True
