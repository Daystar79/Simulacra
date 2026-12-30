"""Character-owned choices and host-owned execution for autonomous turns."""

import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

import relationship_memory  # noqa: E402
from golem_loop_modules.recall import content_terms  # noqa: E402

BASE = {
    "eat": "physiological", "drink": "physiological", "sleep": "physiological",
    "hygiene": "physiological", "comfort": "physiological", "read": "cognitive",
    "learn": "cognitive", "investigate": "cognitive", "reflect": "cognitive",
    "solve": "cognitive", "write": "creative", "draw": "creative",
    "compose": "creative", "design": "creative", "contact": "social",
    "explore": "environmental", "organize": "environmental", "clean": "environmental",
    "play": "recreational", "music": "recreational", "plan": "executive",
    "rest": "inactivity", "observe": "inactivity", "daydream": "inactivity",
    "inactive": "inactivity",
}
INTERNAL = {"inactive", "observe", "daydream", "reflect", "plan"}
OUTCOMES = {"sent", "blocked", "unavailable", "failed", "unknown"}
CHOICES = {"select", "continue", "interrupt", "refuse", "defer", "withdraw", "propose", "inactive"}
REQUEST_CHOICES = {"accept", "refuse", "defer", "withdraw"}


def identifier(value, label):
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:-]{0,159}", value):
        raise ValueError(f"{label} must be a stable identifier")
    return value


def short_text(value, label, limit):
    if not isinstance(value, str) or not value.strip() or len(value) > limit:
        raise ValueError(f"{label} requires nonempty text up to {limit} characters")
    return value


def ensure_schema(db):
    from golem_loop_modules import tables_present
    if tables_present(db, "behavior_branches", "behavior_delivery", "behavior_requests",
                      "behavior_delivery_status", "behavior_delivery_recipient"):
        return
    db.execute("""CREATE TABLE IF NOT EXISTS behavior_branches (
        id TEXT PRIMARY KEY, parent TEXT NOT NULL, description TEXT NOT NULL,
        capability TEXT, event_id TEXT NOT NULL
    )""")
    # Delivery state is operational. Character judgments remain in events.
    db.execute("""CREATE TABLE IF NOT EXISTS behavior_delivery (
        id TEXT PRIMARY KEY, event_id TEXT NOT NULL UNIQUE, recipient TEXT NOT NULL,
        message TEXT NOT NULL, status TEXT NOT NULL, changed REAL NOT NULL
    )""")
    db.execute("CREATE INDEX IF NOT EXISTS behavior_delivery_status ON behavior_delivery(status, changed)")
    db.execute("CREATE INDEX IF NOT EXISTS behavior_delivery_recipient ON behavior_delivery(recipient, status, changed)")
    db.execute("""CREATE TABLE IF NOT EXISTS behavior_requests (
        request_id TEXT NOT NULL, speaker TEXT NOT NULL, event_id TEXT NOT NULL,
        choice TEXT NOT NULL, PRIMARY KEY (request_id, speaker)
    )""")


DEFAULT_INTERVAL_SECONDS = 3600


def ensure_default(config, now):
    """Seed default behavior settings for character-ID profiles that never configured them.

    Autonomous behavior is on by default for profiles with a stable character
    ID; ID-less databases keep the opt-in path. Returns True when it changed config.
    """
    if (config.get("character_id") and "behavior_settings" not in config
            and not config.get("behavior_opt_out")):
        # Default to every simulated activity except contact (which needs an
        # authorized contact entry); an empty capability list would let the
        # timer fire but only offer internal/inactive choices.
        config["behavior_settings"] = {"interval_seconds": DEFAULT_INTERVAL_SECONDS,
                                       "capabilities": sorted(set(BASE) - {"contact"}), "contacts": {}}
        config["behavior_due_at"] = now.timestamp() + DEFAULT_INTERVAL_SECONDS
        config["behavior_defaulted"] = True
        return True
    return False


def ensure_default_capabilities(config):
    """Backfill the pre-fix empty capability list on existing behavior configs.

    Runtimes seeded before the default changed carry capabilities: [] with no
    contacts; that is the old default, not a deliberate internal-only setup,
    so deployment fills in every non-contact activity. A config that set
    contacts (or a nonempty capability list) is left alone. Returns True when
    it changed config.
    """
    settings = config.get("behavior_settings")
    if not isinstance(settings, dict):
        return False
    if settings.get("capabilities") == [] and settings.get("contacts") == {}:
        settings["capabilities"] = sorted(set(BASE) - {"contact"})
        return True
    return False


def configure(db, config, settings, now):
    if not config.get("character_id"):
        raise ValueError("Behavior configuration requires a stable character ID")
    if set(settings) - {"interval_seconds", "capabilities", "contacts", "enabled"}:
        raise ValueError("Unknown behavior configuration field")
    if "enabled" in settings and type(settings["enabled"]) is not bool:
        raise ValueError("enabled must be a boolean")
    if settings.get("enabled") is False:
        config.pop("behavior_settings", None)
        config.pop("behavior_due_at", None)
        config["behavior_opt_out"] = True
        db.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
        return {"status": "disabled"}
    config.pop("behavior_opt_out", None)
    interval = settings.get("interval_seconds", 3600)
    if type(interval) is not int or not 1 <= interval <= 86400:
        raise ValueError("interval_seconds must be from 1 to 86400")
    capabilities = settings.get("capabilities", [])
    if not isinstance(capabilities, list) or any(not isinstance(key, str) or key not in BASE or key == "contact"
                                                for key in capabilities):
        raise ValueError("capabilities must be a list of supported simulated behaviors")
    contacts = settings.get("contacts", {})
    if not isinstance(contacts, dict):
        raise ValueError("contacts must map authorized recipients to delivery settings")
    for recipient, policy in contacts.items():
        identifier(recipient, "Recipient")
        if not isinstance(policy, dict) or set(policy) - {"channel", "quiet_utc", "min_interval_seconds"}:
            raise ValueError("Contact settings require a channel and may set quiet hours and a delivery interval")
        identifier(policy.get("channel"), "Channel")
        quiet = policy.get("quiet_utc", [])
        if (not isinstance(quiet, list) or len(quiet) not in (0, 2)
                or any(type(hour) is not int or not 0 <= hour < 24 for hour in quiet)
                or (quiet and quiet[0] == quiet[1])):
            raise ValueError("quiet_utc must be two different UTC hours or an empty list")
        interval_limit = policy.get("min_interval_seconds", 3600)
        if type(interval_limit) is not int or not 1 <= interval_limit <= 86400:
            raise ValueError("min_interval_seconds must be from 1 to 86400")
    # Preserve the existing deadline when behavior was explicitly configured
    # (not default-seeded) and the interval is unchanged; only set a new
    # deadline for initial config, re-enabling, or a changed interval.
    existing_settings = config.get("behavior_settings")
    existing_due = config.get("behavior_due_at")
    was_defaulted = config.get("behavior_defaulted", False)
    config["behavior_settings"] = {"interval_seconds": interval, "capabilities": sorted(set(capabilities)),
                                   "contacts": contacts}
    config.pop("behavior_defaulted", None)
    if not (existing_settings and existing_due
            and not was_defaulted
            and existing_settings.get("interval_seconds") == interval):
        config["behavior_due_at"] = now.timestamp() + interval
    db.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"status": "configured"}


def delivery_policy(db, settings, recipient, now, *, check_pending=True):
    contact = settings["contacts"].get(recipient)
    if contact is None:
        return "unavailable", None
    start_end = contact.get("quiet_utc")
    if start_end:
        start, end = start_end
        hour = now.astimezone(timezone.utc).hour
        quiet = start <= hour < end if start < end else hour >= start or hour < end
        if quiet:
            return "blocked", None
    recent = db.execute("""SELECT 1 FROM behavior_delivery WHERE recipient=?
        AND (status IN ('in_flight', 'unknown') OR (? AND status='pending')
             OR (status='sent' AND changed>?)) LIMIT 1""",
        (recipient, check_pending, now.timestamp() - contact.get("min_interval_seconds", 3600))).fetchone()
    return ("blocked", None) if recent else ("pending", contact["channel"])


def context(db, config, event, body, activity, speaker, now, cues, baselines=None):
    settings = config["behavior_settings"]
    available = INTERNAL | set(settings["capabilities"])
    contacts = [{"id": recipient, "available": delivery_policy(db, settings, recipient, now)[0] == "pending"}
                for recipient in settings["contacts"]]
    if any(contact["available"] for contact in contacts):
        available.add("contact")
    if activity:
        available -= {"eat", "sleep", "rest"}
    if body["activity"] == "sleeping":
        available &= {"inactive"}
        contacts = [{**contact, "available": False} for contact in contacts]
    terms = content_terms(cues)
    acquired = db.execute("SELECT * FROM behavior_branches ORDER BY rowid DESC")
    acquired = sorted(acquired, key=lambda row: len(terms & content_terms(row["description"])), reverse=True)[:32]
    result = {
        "possibilities": [{"id": key, "discipline": discipline, "available": key in available}
                          for key, discipline in BASE.items()],
        "acquired": [{**dict(row), "available": row["capability"] in available} for row in acquired],
        "contacts": contacts,
        "recent_delivery": [dict(row) for row in db.execute("""
            SELECT id, event_id, recipient, status FROM behavior_delivery
            ORDER BY changed DESC, rowid DESC LIMIT 8
        """)],
    }
    key = event.get("request_id")
    if key and speaker:
        previous = db.execute("SELECT event_id, choice FROM behavior_requests WHERE request_id=? AND speaker=?",
                              (key, speaker)).fetchone()
        if previous:
            result["previous_judgment"] = dict(previous)
    # Relational standing for the current speaker and every contact, so an
    # interruption or request is weighed against the actual bond instead of
    # defaulting to annoyance.
    relational = {}
    for target in dict.fromkeys([speaker, *settings["contacts"]]):
        if not target:
            continue
        entry = relationship_memory.state_at(db, target, now.isoformat(), baselines or {})
        values = entry.get("values") or {}
        relational[target] = {name: (round(value, 2) if isinstance(value, float) else value)
                              for name, value in values.items()}
    if relational:
        result["relational_context"] = relational
    return result


def validate_choice(decision, request):
    if "behavior" not in decision:
        return None
    choice = decision["behavior"]
    if "behavior_context" not in request:
        raise ValueError("Configure behavioral evaluation before sending a behavior decision")
    if not isinstance(choice, dict) or set(choice) - {
        "choice", "branch", "reason", "discovery", "recipient", "message", "delivery_id", "request_choice", "tool_call",
        "opportunity", "expectation",
    }:
        raise ValueError("Invalid behavior decision fields")
    if not isinstance(choice.get("choice"), str) or choice["choice"] not in CHOICES:
        raise ValueError("Unknown behavior choice")
    if "reason" in choice:
        short_text(choice["reason"], "Behavior reason", 500)
    if "request_choice" in choice and (
        not isinstance(choice["request_choice"], str) or choice["request_choice"] not in REQUEST_CHOICES
        or not request["event"].get("request_id")
    ):
        raise ValueError("A request judgment requires a trusted request ID and accept, refuse, defer, or withdraw")
    if choice["choice"] == "select" or "branch" in choice:
        identifier(choice.get("branch"), "Behavior branch")
    if "message" in choice or "recipient" in choice:
        if choice["choice"] != "select" or choice.get("branch") != "contact" or "reply" in decision:
            raise ValueError("An outbound contact uses behavior.message and no ordinary reply")
        short_text(choice.get("message"), "Contact message", 4000)
        identifier(choice.get("recipient"), "Contact recipient")
    if choice["choice"] == "select" and choice.get("branch") == "contact" and "message" not in choice:
        raise ValueError("An outbound contact requires a recipient and message")
    if "delivery_id" in choice:
        if choice["choice"] != "withdraw":
            raise ValueError("Only withdrawal may include a delivery ID")
        short_text(choice["delivery_id"], "Delivery ID", 400)
    return choice


def acquire(db, proposal, event_id):
    if not isinstance(proposal, dict) or set(proposal) - {"id", "parent", "description", "capability"}:
        raise ValueError("A discovery requires an ID, parent discipline or branch, description, and optional capability")
    key = identifier(proposal.get("id"), "Acquired branch")
    parent = identifier(proposal.get("parent"), "Branch parent")
    description = short_text(proposal.get("description"), "Branch description", 500)
    capability = proposal.get("capability")
    if capability is not None and (not isinstance(capability, str) or capability not in BASE or capability == "contact"):
        raise ValueError("Branch capability must be an existing simulated capability")
    if key in BASE or key in BASE.values():
        raise ValueError("An acquired branch cannot replace a base behavior or discipline")
    if parent not in BASE and parent not in BASE.values() and not db.execute(
        "SELECT 1 FROM behavior_branches WHERE id=?", (parent,),
    ).fetchone():
        raise ValueError("Branch parent must already exist")
    existing = db.execute("SELECT parent, description, capability FROM behavior_branches WHERE id=?", (key,)).fetchone()
    if existing:
        if tuple(existing) != (parent, description, capability):
            raise ValueError("The acquired branch ID is already used")
        return key
    equivalent = db.execute("""SELECT id FROM behavior_branches
        WHERE parent=? AND capability IS ? AND lower(trim(description))=lower(trim(?))
        ORDER BY rowid LIMIT 1""", (parent, capability, description)).fetchone()
    if equivalent:
        return equivalent["id"]
    db.execute("INSERT INTO behavior_branches VALUES (?, ?, ?, ?, ?)", (key, parent, description, capability, event_id))
    return key


def record_choice(db, config, request, choice, speaker, now):
    """Return execution availability without mutating the character's choice."""
    event = request["event"]
    key = event.get("request_id")
    judgment = choice.get("request_choice")
    if judgment is None and choice["choice"] in {"refuse", "defer", "withdraw"}:
        judgment = choice["choice"]
    if key and speaker and judgment:
        db.execute("""INSERT INTO behavior_requests VALUES (?, ?, ?, ?)
            ON CONFLICT(request_id, speaker) DO UPDATE SET event_id=excluded.event_id, choice=excluded.choice""",
            (key, speaker, event["id"], judgment),
        )
    result = {"acquired_branch": acquire(db, choice["discovery"], event["id"])} if "discovery" in choice else {}
    if "delivery_id" in choice:
        updated = db.execute("UPDATE behavior_delivery SET status='withdrawn', changed=? WHERE id=? AND status='pending'",
                             (now.timestamp(), choice["delivery_id"])).rowcount
        return {**result, "status": "withdrawn" if updated else "unavailable"}
    if choice["choice"] != "select":
        return {**result, "status": choice["choice"]}
    branch = choice["branch"]
    if branch == "contact":
        recipient = choice["recipient"]
        status, _ = delivery_policy(db, config["behavior_settings"], recipient, now)
        if request["tick"]["next_history"]["activity"] == "sleeping":
            status = "blocked"
        delivery_id = f"{config['character_id']}:{event['id']}"
        db.execute("INSERT INTO behavior_delivery VALUES (?, ?, ?, ?, ?, ?)",
                   (delivery_id, event["id"], recipient, choice["message"], status, now.timestamp()))
        return {**result, "status": status, "delivery_id": delivery_id}
    options = request["behavior_context"]
    possible = next((item for item in (*options["possibilities"], *options["acquired"]) if item["id"] == branch), None)
    return {**result, "status": "selected" if possible and possible["available"] else "unavailable"}


def claim(db, config, now):
    settings = config.get("behavior_settings")
    if settings is None:
        raise ValueError("Configure behavioral evaluation before claiming delivery")
    for row in db.execute("SELECT * FROM behavior_delivery WHERE status='pending' ORDER BY changed, rowid"):
        status, channel = delivery_policy(db, settings, row["recipient"], now, check_pending=False)
        if status != "pending":
            update_delivery(db, row, status, now)
            continue
        update_delivery(db, row, "in_flight", now)
        return {"id": row["id"], "channel": channel, "recipient": row["recipient"], "message": row["message"]}
    return None


def update_delivery(db, row, status, now):
    db.execute("UPDATE behavior_delivery SET status=?, changed=? WHERE id=?",
               (status, now.timestamp(), row["id"]))
    db.execute("""UPDATE events SET request=json_set(request,
        '$.behavior_resolution.delivery_status', ?, '$.behavior_resolution.delivery_at', ?)
        WHERE id=?""", (status, now.isoformat(), row["event_id"]))


def acknowledge(db, confirmation, now):
    delivery_id = confirmation.get("id")
    status = confirmation.get("status")
    if (set(confirmation) != {"id", "status"} or not isinstance(delivery_id, str)
            or not isinstance(status, str) or status not in OUTCOMES):
        raise ValueError("Delivery result requires an ID and a status of sent, blocked, unavailable, failed, or unknown")
    row = db.execute("SELECT id, event_id, status FROM behavior_delivery WHERE id=?", (delivery_id,)).fetchone()
    if row is None or row["status"] not in (status, "in_flight", "unknown"):
        raise ValueError("Delivery must be claimed before recording its result")
    if row["status"] != status:
        update_delivery(db, row, status, now)
    return {"id": delivery_id, "status": status}


def metrics(db):
    counts = db.execute("""SELECT count(*) AS timer_evaluations,
        count(CASE WHEN status='resolved' THEN 1 END) AS resolved_evaluations,
        count(CASE WHEN status='resolved' AND json_extract(decision,'$.behavior.choice')='inactive'
            THEN 1 END) AS inactive_evaluations,
        count(CASE WHEN json_extract(request,'$.behavior_resolution.status') IN ('completed','ongoing')
            OR json_extract(request,'$.behavior_resolution.delivery_status')='sent'
            THEN 1 END) AS applied_actions,
        coalesce(sum(json_extract(request, '$.behavior_model_ms')), 0) AS model_ms
        FROM events WHERE json_extract(input, '$.trigger')='behavior_timer'""").fetchone()
    from golem_loop_modules import residue
    residue.ensure_schema(db)
    # Counts only: no private text, reasons or corrections are exposed here.
    rejections = dict(db.execute("SELECT gate, count(*) FROM rejection_log GROUP BY gate").fetchall())
    return {
        **dict(counts),
        "acquired_branches": db.execute("SELECT count(*) FROM behavior_branches").fetchone()[0],
        "delivery_statuses": dict(db.execute("SELECT status, count(*) FROM behavior_delivery GROUP BY status")),
        "rejections_by_gate": rejections,
        # Voluntary silence (an accepted inactive choice, no public output)
        # stays distinct from a timer turn that never resolved.
        "silent_evaluations": db.execute("""SELECT count(*) FROM events
            WHERE json_extract(input, '$.trigger')='behavior_timer' AND status='resolved'
              AND json_extract(decision,'$.behavior.choice')='inactive'
              AND json_extract(decision,'$.presentation.says') IS NULL""").fetchone()[0],
        "failed_evaluations": db.execute("""SELECT count(*) FROM events
            WHERE json_extract(input, '$.trigger')='behavior_timer' AND status<>'resolved'""").fetchone()[0],
        "opportunities_offered": db.execute("""SELECT coalesce(sum(
            json_array_length(json_extract(request, '$.behavior_context.opportunities'))), 0)
            FROM events WHERE json_extract(input, '$.trigger')='behavior_timer'""").fetchone()[0],
    }
