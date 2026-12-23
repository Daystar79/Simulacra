"""Trusted host inventory and receipts for effects outside the simulation."""

import json
from datetime import datetime

from golem_loop_modules.behavior import BASE, identifier, short_text
from golem_loop_modules.decision_packet import PacketError

RESULTS = {"completed", "unavailable", "blocked", "failed", "unknown"}
QUEUE_LIMIT = 16
RECEIPT_PREFIX = "world-result:"


def inventory(snapshot):
    if not isinstance(snapshot, dict) or snapshot.keys() - {"tools", "observations"}:
        raise ValueError("World inventory requires tools and optional observations")
    observations = snapshot.get("observations", [])
    tools = snapshot.get("tools", [])
    if not isinstance(observations, list) or len(observations) > 16:
        raise ValueError("World observations must be a list of at most 16 items")
    if not isinstance(tools, list) or len(tools) > 32:
        raise ValueError("World tools must be a list of at most 32 items")
    registered = {}
    for tool in tools:
        if not isinstance(tool, dict) or tool.keys() != {"id", "branch", "description"}:
            raise ValueError("Each world tool needs id, branch, and description")
        tool_id = identifier(tool["id"], "World tool")
        branch = tool["branch"]
        if (tool_id in registered or not isinstance(branch, str) or branch not in BASE
                or branch in {"contact", "inactive"}):
            raise ValueError("World tools need a unique ID and an ordinary action branch")
        short_text(tool["description"], "World tool description", 500)
        registered[tool_id] = tool
    return {
        "tools": list(registered.values()),
        "observations": [short_text(item, "World observation", 500) for item in observations],
    }


def select(config, request, decision):
    """Validate a model choice against the inventory frozen with this turn."""
    choice = decision.get("behavior") or {}
    if "tool_call" not in choice:
        return None
    call = choice["tool_call"]
    if (choice.get("choice") != "select" or request["tick"]["next_history"]["activity"] == "sleeping"
            or choice.keys() - {"choice", "branch", "reason", "tool_call", "opportunity", "expectation"}
            or not isinstance(call, dict) or call.keys() != {"id", "arguments"}
            or not isinstance(call.get("id"), str) or not isinstance(call.get("arguments"), dict)):
        raise PacketError("While awake, select an available world tool using its branch, ID, and arguments")
    available = (request.get("world") or {}).get("tools", [])
    if not any(tool["id"] == call["id"] and tool["branch"] == choice["branch"] for tool in available):
        raise PacketError("Choose an available world tool and its matching branch")
    try:
        arguments = json.dumps(call["arguments"], ensure_ascii=False, allow_nan=False).encode("utf-8")
    except (TypeError, ValueError) as error:
        raise PacketError("World tool arguments must be finite JSON") from error
    if len(arguments) > 16000:
        raise PacketError("World tool arguments exceed 16000 bytes")
    allowed = {"id", "character_id", "behavior", "body_check", "need_deferral", "focus"}
    if request["event"]["kind"] == "incoming":
        allowed |= {"reply", "presentation"}
    if decision.keys() - allowed:
        raise PacketError("Report world effects only after the host confirms the result")
    if not config.get("character_id") or len(config.get("world_action_queue", [])) >= QUEUE_LIMIT:
        raise PacketError("The private world action queue is unavailable. Choose another way to proceed.")
    return {"status": "tool_pending", "tool": call["id"], "branch": choice["branch"],
            "action_id": f"{config['character_id']}:{request['event']['id']}"}


def queue(db, config, event_id):
    pending = [*config.get("world_action_queue", []), event_id]
    db.execute("UPDATE runtime SET data=json_set(data, '$.world_action_queue', json(?)) WHERE id=1",
               (json.dumps(pending),))


def _rows(db, config):
    for event_id in config.get("world_action_queue", []):
        row = db.execute(
            "SELECT decision, json_extract(request, '$.behavior_resolution') FROM events WHERE id=?",
            (event_id,),
        ).fetchone()
        if row and row[1]:
            yield event_id, json.loads(row[0]), json.loads(row[1])


def _update(db, event_id, result, status, now, detail=None):
    result = {**result, "status": status, "changed_at": now.isoformat()}
    if detail is not None:
        result["result"] = detail
    db.execute("UPDATE events SET request=json_set(request, '$.behavior_resolution', json(?)) WHERE id=?",
               (json.dumps(result), event_id))
    return result


def _remove(db, config, event_id):
    config["world_action_queue"] = [item for item in config["world_action_queue"] if item != event_id]
    db.execute("UPDATE runtime SET data=json_set(data, '$.world_action_queue', json(?)) WHERE id=1",
               (json.dumps(config["world_action_queue"]),))


def _record_result(db, config, result, event_id, now):
    history = [entry for entry in config.get("world_results", []) if entry["action_id"] != result["action_id"]]
    config["world_results"] = [*history[-7:], result]
    db.execute("UPDATE runtime SET data=json_set(data, '$.world_results', json(?)) WHERE id=1",
               (json.dumps(config["world_results"]),))
    # Work can finish while the character sleeps. Keep the result for the
    # next natural wake without interrupting a sleep she already chose.
    if config["history"].get("activity") == "sleeping":
        return
    last = config["history"].get("last_event_at")
    due = max(now, datetime.fromisoformat(last)) if last else now
    receipt_id = f"{RECEIPT_PREFIX}{event_id}:{result['status']}"
    receipt = {"id": receipt_id, "kind": "world", "at": due.isoformat(), "world_result": result}
    db.execute("INSERT OR IGNORE INTO events (id, due, input) VALUES (?, ?, ?)",
               (receipt_id, due.timestamp(), json.dumps(receipt)))


def pending(db, config):
    return any(result["status"] == "tool_pending" for _, _, result in _rows(db, config))


def outstanding(db, config):
    return [result for _, _, result in _rows(db, config)]


def claim(db, config, snapshot, now):
    available = {(tool["id"], tool["branch"]) for tool in inventory(snapshot)["tools"]}
    capabilities = (config.get("behavior_settings") or {}).get("capabilities", [])
    for event_id, decision, result in _rows(db, config):
        if result["status"] != "tool_pending":
            continue
        if result["branch"] not in capabilities or (result["tool"], result["branch"]) not in available:
            recorded = _update(db, event_id, result, "unavailable", now)
            _record_result(db, config, recorded, event_id, now)
            _remove(db, config, event_id)
            continue
        _update(db, event_id, result, "tool_in_flight", now)
        return {"id": result["action_id"], "tool": result["tool"],
                "arguments": decision["behavior"]["tool_call"]["arguments"]}
    return None


def acknowledge(db, config, confirmation, now):
    action_id, status = confirmation.get("id"), confirmation.get("status")
    prefix = f"{config.get('character_id')}:"
    if (confirmation.keys() - {"id", "status", "result"} or not isinstance(action_id, str)
            or not action_id.startswith(prefix) or not isinstance(status, str) or status not in RESULTS):
        raise ValueError("World result requires a valid action ID and terminal status")
    detail = confirmation.get("result")
    if "result" in confirmation:
        short_text(detail, "Observed world result", 1000)
    if status == "completed" and detail is None:
        raise ValueError("A completed world action requires an observed result")
    event_id = action_id[len(prefix):]
    row = db.execute("SELECT json_extract(request, '$.behavior_resolution') FROM events WHERE id=?",
                     (event_id,)).fetchone()
    result = json.loads(row[0]) if row and row[0] else {}
    if result.get("action_id") != action_id:
        raise ValueError("Unknown world action")
    if result["status"] != status or result.get("result") != detail:
        if result["status"] not in {"tool_in_flight", "unknown"}:
            raise ValueError("Claim a world action before recording its result")
        recorded = _update(db, event_id, result, status, now, detail)
        _record_result(db, config, recorded, event_id, now)
        if status != "unknown":
            _remove(db, config, event_id)
    return {"id": action_id, "status": status}
