"""Golem's persistent readings for boredom and object-bound curiosity."""

from golem_loop_modules.projection import cue_band, message_text
from golem_loop_modules.recall import content_terms

# Initial calibration in waking hours. Fractional state is retained between ticks.
BOREDOM_PER_HOUR = 6
CURIOSITY_RESTING_LEVEL = 8
CURIOSITY_HALF_LIFE_HOURS = 14 * 24
CURIOSITY_CUE_GAIN = 12
TARGET_LIMIT = 24


def advance(config, request, snapshot, *, observations=None):
    previous = config.get("autonomy_drives") or {}
    history = config["history"]
    activity = request.get("activity") or {}
    elapsed = min(24, request["tick"]["golem_meta"]["elapsed_ms"] / 3_600_000)
    awake = history.get("activity", "awake") == "awake"
    holding_attention = bool(activity and history.get("appraisal_effects", {}).get("interest", 0) >= 40)
    seen = previous.get("observations", [])
    observations = [] if observations is None else observations
    new_observations = [item for item in observations if item not in seen]
    seen = list(dict.fromkeys([*seen, *observations]))[-32:]
    books = (request.get("reading_shelf") or {}).get("books", [])
    bookmarks = {item["id"]: item["next_chunk"] for item in books}
    last_bookmarks = previous.get("bookmarks", {})
    new_passage = any(position > last_bookmarks.get(book_id, position) for book_id, position in bookmarks.items())
    last_result = next((result["action_id"] for result in reversed(config.get("world_results", []))
                        if result["status"] == "completed"), None)
    new_result = bool(last_result and last_result != previous.get("last_result"))
    novel = bool(new_observations or new_passage or new_result)
    boredom = previous.get("boredom", 0.0)
    focus = [activity.get("id"), activity.get("kind")]
    if awake:
        if novel or holding_attention:
            boredom -= 12 * elapsed + (8 if novel else 0)
        else:
            repeated = bool(activity and focus == previous.get("activity"))
            boredom += BOREDOM_PER_HOUR * elapsed * (1.5 if repeated else 1)
    boredom = max(0.0, min(100.0, boredom))

    candidates = [
        (f"book:{item['id']}", item["title"], "read", item["next_chunk"], item["id"])
        for item in books if not item["finished"]
    ]
    candidates += [
        (f"goal:{goal_id}", goal["objective"], "investigate", None, goal_id)
        for goal_id, goal in (request.get("current_goals") or {}).items()
        if goal.get("status", "active") == "active" and goal.get("objective")
    ]
    prior_targets = previous.get("targets", {})
    event = request["event"]
    cues = content_terms(" ".join([message_text(event), str(event.get("topic", "")), *new_observations]))
    targets = {}
    for target_id, label, branch, progress, source_id in candidates[:TARGET_LIMIT]:
        prior = prior_targets.get(target_id)
        if prior is None:
            level = 20
        elif prior["progress"] != progress:
            level = max(CURIOSITY_RESTING_LEVEL, prior["level"] - 15)
        else:
            level = prior["level"]
            if awake:
                level = CURIOSITY_RESTING_LEVEL + (level - CURIOSITY_RESTING_LEVEL) * 2 ** (
                    -elapsed / CURIOSITY_HALF_LIFE_HOURS)
        if awake and cues & content_terms(label):
            level += CURIOSITY_CUE_GAIN
        targets[target_id] = {"label": label, "branch": branch, "source": source_id,
                              "progress": progress, "level": min(100.0, level)}
    config["autonomy_drives"] = {
        "boredom": boredom, "targets": targets, "observations": seen,
        "activity": focus, "bookmarks": bookmarks, "last_result": last_result,
    }
    if request["event"].get("trigger") == "behavior_timer" and snapshot["autonomic_state"]["activity"] == "awake":
        band = cue_band(boredom) or "quiet"
        request["behavior_context"]["drives"] = {
            "boredom": {"level": round(boredom, 1), "band": band},
            "curiosity": [
                {"target": key, "label": item["label"], "branch": item["branch"], "source": item["source"],
                 "level": round(item["level"], 1), "band": cue_band(item["level"])}
                for key, item in targets.items()
            ],
        }
        if band in {"present", "strong"}:
            request["behavior_context"]["drives"]["boredom"]["opportunity"] = (
                "Consider an available change of activity if you want one."
            )
