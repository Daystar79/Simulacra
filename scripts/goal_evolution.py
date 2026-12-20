"""Interpret host-observed choices and changes to a character's goals."""

STATUSES = {"active", "blocked", "dormant", "completed", "abandoned"}
CHOICES = {"pursued", "passed", "prevented"}
GOAL_FIELDS = {"objective", "motivation", "horizon", "progress", "status", "commitment"}

# Known-alias tables: keys an SLM commonly invents mapped onto contract fields.
# Only values actually supplied are mapped; nothing is invented.
GOAL_KEY_ALIASES = {"note": "evidence", "notes": "evidence", "grounding": "evidence",
                    "target": "objective", "state": "status", "why": "motivation"}
MOTIVATION_KEY_ALIASES = {"why": "reason", "cause": "reason", "note": "evidence", "notes": "evidence",
                          "grounding": "evidence", "level": "strength", "intensity": "strength",
                          "value": "strength", "state": "status", "phase": "status"}


def _repair_event_entry(change, valid_keys, aliases):
    """Deterministic structural repair of one event entry (mirrors the Rust
    host's repair mode): map known aliases onto contract fields, drop unknown
    keys, and coerce a supplied ``strength`` to an integer 0..100 (Python
    round() is half-to-even, matching the Rust side). Semantics are still
    validated strictly afterwards; missing meaning is never invented."""
    repaired = {}
    for key, value in change.items():
        if key in valid_keys:
            repaired[key] = value
        elif key in aliases and aliases[key] not in change and aliases[key] not in repaired:
            repaired[aliases[key]] = value
        # unknown keys are dropped
    strength = repaired.get("strength")
    if isinstance(strength, bool):
        pass  # leave for semantic validation to reject
    elif isinstance(strength, (int, float)):
        repaired["strength"] = max(0, min(100, round(strength)))
    elif isinstance(strength, str):
        try:
            repaired["strength"] = max(0, min(100, round(float(strength.strip()))))
        except ValueError:
            pass
    return repaired


def current_goals(authored, durable, runtime):
    """Overlay only changed fields. Preserve legacy goal descriptions and log-only goals."""
    goals = {}
    for layer in (authored, durable, runtime):
        if not isinstance(layer, dict):
            continue  # Unkeyed legacy notes stay in the original card passed to the host.
        for goal_id, fields in layer.items():
            entry = goals.setdefault(goal_id, {"status": "active"})
            if isinstance(fields, str):
                entry["objective"] = fields
            elif isinstance(fields, dict):
                entry.update(fields)
    return goals


def record_goal_events(config, request, changes):
    """Apply one resolved turn's observations and goal amendments to its runtime state."""
    if not isinstance(changes, dict):
        raise ValueError("goal_events must be a mapping keyed by goal ID")
    known = request.get("current_goals")
    if known is None:  # Pending requests created before this feature.
        known = current_goals(request.get("goals"), request.get("goal_updates"), config.get("goal_changes"))
    valid_goal_keys = GOAL_FIELDS | {"evidence", "choice"}
    for goal_id, change in changes.items():
        if not isinstance(goal_id, str) or not goal_id.strip() or not isinstance(change, dict):
            raise ValueError("Each goal event requires a nonempty goal ID and an object")
        change = _repair_event_entry(change, valid_goal_keys, GOAL_KEY_ALIASES)
        unknown = change.keys() - valid_goal_keys
        if unknown or any(not isinstance(value, str) or not value.strip() for value in change.values()):
            raise ValueError("Goal events require known fields with nonempty text values")
        if "evidence" not in change:
            raise ValueError("Describe the observed event or choice supporting the goal event")
        if goal_id not in known and "objective" not in change:
            raise ValueError("A newly formed goal requires an objective")
        if "status" in change and change["status"] not in STATUSES:
            raise ValueError("Unknown goal status")
        fields = {key: change[key] for key in GOAL_FIELDS if key in change}
        if not fields and "choice" not in change:
            raise ValueError("A goal event requires a choice or a goal amendment")
        summary = config.setdefault("goal_evidence", {}).setdefault(goal_id, {"choices": {}})
        if "choice" in change:
            choice = change["choice"]
            if choice not in CHOICES:
                raise ValueError("Goal choice must be pursued, passed, or prevented")
            counts = summary["choices"]
            counts[choice] = counts.get(choice, 0) + 1
        summary.update(last_event=request["event"]["id"], at=request["at"], evidence=change["evidence"])
        if fields:
            config.setdefault("goal_changes", {}).setdefault(goal_id, {}).update(fields)


MOTIVATION_STATUSES = {"active", "dormant", "abandoned"}
MOTIVATION_FIELDS = {"reason", "strength", "status"}


def current_motivations(authored, changes):
    """Overlay experience-driven changes while retaining authored motivation details."""
    if not changes:
        return authored
    current = dict(authored) if isinstance(authored, dict) else {}
    for key, amendment in changes.items():
        original = current.get(key)
        if isinstance(original, str):
            original = {"reason": original}
        elif type(original) in (int, float):
            original = {"strength": original}
        current[key] = {**original, **amendment} if isinstance(original, dict) else dict(amendment)
    return current


def record_motivation_events(config, request, changes):
    """Record the character's reassessment and the scene time of its evidence."""
    if not isinstance(changes, dict):
        raise ValueError("motivation_events must be a mapping keyed by motivation ID")
    known = request.get("motivations") or {}
    for key, change in changes.items():
        if not isinstance(key, str) or not key.strip() or not isinstance(change, dict):
            raise ValueError("Each motivation event requires a nonempty ID and an object")
        change = _repair_event_entry(change, MOTIVATION_FIELDS | {"evidence"}, MOTIVATION_KEY_ALIASES)
        evidence = change.get("evidence")
        fields = {name: value for name, value in change.items() if name in MOTIVATION_FIELDS}
        if not isinstance(evidence, str) or not evidence.strip() or not fields or change.keys() - MOTIVATION_FIELDS - {"evidence"}:
            raise ValueError("Motivation events require evidence and a supported change")
        if (not isinstance(known, dict) or key not in known) and "reason" not in fields:
            raise ValueError("A new motivation requires a reason")
        if "reason" in fields and (not isinstance(fields["reason"], str) or not fields["reason"].strip()):
            raise ValueError("Motivation reason must be nonempty text")
        if "strength" in fields and (type(fields["strength"]) is not int or not 0 <= fields["strength"] <= 100):
            raise ValueError("Motivation strength must be an integer from 0 to 100")
        if "status" in fields and (not isinstance(fields["status"], str) or fields["status"] not in MOTIVATION_STATUSES):
            raise ValueError("Unknown motivation status")
        config.setdefault("motivation_changes", {}).setdefault(key, {}).update(fields)
        config.setdefault("motivation_evidence", {})[key] = {
            "at": request["at"], "event_id": request["event"]["id"], "evidence": evidence,
        }
