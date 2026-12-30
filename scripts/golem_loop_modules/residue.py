"""Automatic decision residue: a short causal note stored when a turn resolves.

The table is created only if it is missing. Existing tables, columns, and
character rows are left alone. Hosts do not have to emit `remember` for the
next turns to see what was just chosen.
"""

from __future__ import annotations

import json
import re
from datetime import datetime, timedelta, timezone

from golem_loop_modules.projection import message_text, resolve_relationship_target


# Fresh enough to matter on the next few turns; older notes need a real match.
FRESH_SECONDS = 30 * 60
FADE_SECONDS = 2 * 60 * 60
DROP_SECONDS = 12 * 60 * 60
RETAIN_SECONDS = 36 * 60 * 60
KEEP_ROWS = 40

_WORD = re.compile(r"[a-z0-9']{4,}")


def ensure_schema(connection) -> None:
    """Add the residue table when it is not already there. Never alters other tables."""
    from golem_loop_modules import tables_present
    if tables_present(connection, "decision_residue", "decision_residue_at",
                      "rejection_log", "rejection_log_at"):
        return
    connection.execute("""CREATE TABLE IF NOT EXISTS decision_residue (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        event_id TEXT NOT NULL,
        at TEXT NOT NULL,
        chosen TEXT NOT NULL,
        available_because TEXT NOT NULL,
        consequence TEXT NOT NULL,
        drives TEXT NOT NULL DEFAULT '',
        goals TEXT NOT NULL DEFAULT '[]',
        interlocutor TEXT NOT NULL DEFAULT '',
        topic TEXT NOT NULL DEFAULT ''
    )""")
    connection.execute(
        "CREATE INDEX IF NOT EXISTS decision_residue_at ON decision_residue(at)"
    )
    connection.execute("""CREATE TABLE IF NOT EXISTS rejection_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        event_id TEXT,
        at TEXT NOT NULL,
        gate TEXT NOT NULL,
        reason TEXT NOT NULL DEFAULT '',
        detail TEXT NOT NULL DEFAULT ''
    )""")
    connection.execute(
        "CREATE INDEX IF NOT EXISTS rejection_log_at ON rejection_log(at)"
    )


def record_rejection(connection, event_id, gate, reason, detail="", at=None) -> None:
    """Record a gate rejection or annulled choice in a queryable log."""
    ensure_schema(connection)
    stamp = at or datetime.now(timezone.utc).isoformat()
    connection.execute(
        "INSERT INTO rejection_log (event_id, at, gate, reason, detail) VALUES (?, ?, ?, ?, ?)",
        (event_id, stamp, gate, reason, detail),
    )


def rejection_summary(connection, limit=100) -> dict:
    """Aggregate rejection log for host review."""
    ensure_schema(connection)
    rows = connection.execute(
        "SELECT gate, reason, count(*) as n FROM rejection_log GROUP BY gate, reason ORDER BY n DESC"
    ).fetchall()
    recent = connection.execute(
        "SELECT event_id, at, gate, reason, detail FROM rejection_log ORDER BY id DESC LIMIT ?",
        (max(1, limit),),
    ).fetchall()
    total = connection.execute("SELECT count(*) FROM rejection_log").fetchone()[0]
    return {
        "total_rejections": total,
        "by_gate": [{"gate": r[0], "reason": r[1], "count": r[2]} for r in rows],
        "recent": [dict(r) for r in recent],
    }


def _clip(text, limit=400) -> str:
    text = " ".join(text.split())
    if len(text) <= limit:
        return text
    return text[: limit - 1].rstrip() + "…"


def _terms(text) -> set[str]:
    if not isinstance(text, str):
        return set()
    return set(_WORD.findall(text.casefold()))


def _deferral_reason(decision) -> str:
    deferral = decision.get("need_deferral")
    reasons = []
    items = deferral if isinstance(deferral, list) else [deferral]
    for item in items:
        if isinstance(item, dict) and isinstance(item.get("reason"), str) and item["reason"].strip():
            reasons.append(item["reason"].strip())
    return "; ".join(reasons)


def record_decision(connection, request, decision, *, blocked=False) -> None:
    """Store what was chosen, why it was available, and the immediate consequence."""
    ensure_schema(connection)
    event = request.get("event") or {}
    snapshot = request["tick"]["psychosomatic_snapshot"]
    body = snapshot.get("autonomic_state") or {}
    arbitration = snapshot.get("priority_arbitration") or {}
    pieces = []
    for key in ("action", "outcome", "reply"):
        if isinstance(decision.get(key), str) and decision[key].strip():
            pieces.append(decision[key].strip())
    behavior = decision.get("behavior") if isinstance(decision.get("behavior"), dict) else {}
    if behavior.get("choice"):
        pieces.append(f"behavior {behavior['choice']}")
    reason = behavior.get("reason") if isinstance(behavior.get("reason"), str) else ""
    deferral = _deferral_reason(decision)
    if deferral:
        pieces.append(f"need deferred: {deferral}")
    chosen = _clip(" | ".join(pieces) or "no outward action")
    drive = arbitration.get("winning_drive") or ""
    available = (
        f"winning_drive={drive}; arbitration={arbitration.get('arbitration_status')}; "
        f"regime={body.get('cognitive_regime')}; pressure_band={body.get('pressure_band', 'open')}"
    )
    extra = "; ".join(part for part in (reason.strip(), deferral) if part)
    if extra:
        available = _clip(f"{available}; {extra}")
    if blocked:
        consequence = "blocked; body and goals unchanged"
    else:
        parts = []
        activity = decision.get("activity") if isinstance(decision.get("activity"), dict) else None
        if activity and activity.get("op"):
            parts.append(f"activity {activity.get('op')} {activity.get('id', '')}".strip())
        if isinstance(decision.get("outcome"), str) and decision["outcome"].strip():
            parts.append(decision["outcome"].strip())
        elif isinstance(decision.get("reply"), str) and decision["reply"].strip():
            parts.append("reply sent")
        if deferral:
            parts.append("pressing need deferred")
        consequence = _clip("; ".join(parts) or "no immediate outward consequence")
    goals = [key for key in (request.get("current_goals") or {}) if isinstance(key, str)][:8]
    interlocutor = resolve_relationship_target(event) or ""
    topic = event.get("topic") if isinstance(event.get("topic"), str) else ""
    at = request.get("at") or ""
    connection.execute(
        """INSERT INTO decision_residue
           (event_id, at, chosen, available_because, consequence, drives, goals, interlocutor, topic)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)""",
        (event.get("id") or "", at, chosen, available, consequence, drive,
         json.dumps(goals), interlocutor, topic),
    )
    _prune(connection, at)


def _prune(connection, at: str) -> None:
    if not at:
        return
    try:
        moment = datetime.fromisoformat(at)
    except ValueError:
        return
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=timezone.utc)
    cutoff = (moment - timedelta(seconds=RETAIN_SECONDS)).isoformat()
    connection.execute("DELETE FROM decision_residue WHERE at < ?", (cutoff,))
    connection.execute(
        """DELETE FROM decision_residue WHERE id NOT IN (
               SELECT id FROM decision_residue ORDER BY id DESC LIMIT ?
           )""",
        (KEEP_ROWS,),
    )


def _age_seconds(at: str, row_at: str) -> float | None:
    try:
        current = datetime.fromisoformat(at)
        previous = datetime.fromisoformat(row_at)
    except (TypeError, ValueError):
        return None
    if current.tzinfo is None:
        current = current.replace(tzinfo=timezone.utc)
    if previous.tzinfo is None:
        previous = previous.replace(tzinfo=timezone.utc)
    return max(0.0, (current - previous).total_seconds())


def relevant_for_event(connection, event, goals, at: str) -> dict | None:
    """The one recent residue that still bears on this event, or None."""
    if not connection.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='decision_residue'"
    ).fetchone():
        return None
    # Quiet choices and reasons already appear in recent continuity. Leave
    # their narration in the ledger, including rows written before this filter.
    rows = connection.execute(
        """SELECT r.event_id, r.at, r.chosen, r.available_because, r.consequence,
                  r.drives, r.goals, r.interlocutor, r.topic
           FROM decision_residue AS r LEFT JOIN events AS e ON e.id=r.event_id
           WHERE coalesce(json_extract(e.input, '$.kind'), '') != 'idle'
              OR (coalesce(json_extract(e.decision, '$.behavior.choice'), '') != 'inactive'
                  AND coalesce(json_extract(e.request, '$.behavior_resolution.status'), '') != 'inactive')
           ORDER BY r.id DESC LIMIT 8"""
    ).fetchall()
    if not rows:
        return None
    event = event or {}
    goal_ids = [key for key in (goals or {}) if isinstance(key, str)]
    hay = _terms(" ".join(
        part for part in (
            message_text(event),
            event.get("context") if isinstance(event.get("context"), str) else "",
            event.get("topic") if isinstance(event.get("topic"), str) else "",
            event.get("text") if isinstance(event.get("text"), str) else "",
            " ".join(goal_ids),
        ) if part
    ))
    target = resolve_relationship_target(event) or ""
    best = None
    for row in rows:
        age = _age_seconds(at, row["at"])
        if age is None or age > RETAIN_SECONDS:
            continue
        blob = " ".join(
            part for part in (row["chosen"], row["consequence"], row["topic"], row["available_because"])
            if isinstance(part, str)
        )
        overlap = _terms(blob) & hay
        score = min(8, 2 * len(overlap))
        same_person = bool(target and row["interlocutor"] and target.casefold() == row["interlocutor"].casefold())
        if same_person and age <= FADE_SECONDS:
            score += 4
        continuing = event.get("kind") in ("idle", "plan") and age <= FRESH_SECONDS
        if continuing:
            score = max(score, 2)
        if score < 2:
            continue
        if age > FADE_SECONDS and score < 4:
            continue
        if age > DROP_SECONDS and score < 6:
            continue
        rank = (score, -age)
        if best is None or rank > best[0]:
            best = (rank, row, age, score)
    if best is None:
        return None
    _, row, age, score = best
    surfaced = {
        "event_id": row["event_id"],
        "at": row["at"],
        "chosen": row["chosen"],
        "available_because": row["available_because"],
        "consequence": row["consequence"],
        "seconds_ago": round(age, 1),
        "relevance": score,
    }
    if row["interlocutor"]:
        surfaced["interlocutor"] = row["interlocutor"]
    if row["drives"]:
        surfaced["winning_drive"] = row["drives"]
    return surfaced
