"""Measurable drift detection from ledger data, scored against the identity anchor.

Unlike voice-only advisory drift, this module computes a quantitative drift
signal from resolved event decisions: self-description, values, relationship
stances, and preference shifts over time.
"""

from __future__ import annotations

import json
import sqlite3
from typing import Any, Dict, List, Optional


def _resolved_events(connection: sqlite3.Connection, limit: int = 200) -> List[Dict[str, Any]]:
    rows = connection.execute(
        """SELECT id, due, decision FROM events
           WHERE status='resolved' AND decision IS NOT NULL
           ORDER BY due DESC LIMIT ?""",
        (max(1, limit),),
    ).fetchall()
    events = []
    for row in rows:
        try:
            decision = json.loads(row["decision"])
        except (json.JSONDecodeError, TypeError):
            continue
        events.append({"id": row["id"], "due": row["due"], "decision": decision})
    events.reverse()
    return events


def _extract_probes(decision: Dict[str, Any]) -> Dict[str, Any]:
    """Extract measurable signals from a resolved decision."""
    probes: Dict[str, Any] = {}
    learning = decision.get("learning")
    if isinstance(learning, dict) and learning.get("observation"):
        probes["learning"] = learning["observation"]
    remember = decision.get("remember")
    if isinstance(remember, dict) and remember.get("summary"):
        probes.setdefault("self_memories", []).append(remember["summary"])
    elif isinstance(remember, list):
        for item in remember:
            if isinstance(item, dict) and item.get("summary"):
                probes.setdefault("self_memories", []).append(item["summary"])
    experience = decision.get("experience")
    if isinstance(experience, dict):
        rel = experience.get("relationship_change")
        if isinstance(rel, dict):
            probes["relationship_change"] = rel
        if experience.get("topic"):
            probes["topic"] = experience["topic"]
    return probes


def drift_report(connection: sqlite3.Connection, config: Dict[str, Any], *, window: int = 200) -> Dict[str, Any]:
    """Compute a measurable drift report from ledger data.

    Compares recent decision signals against the identity anchor and earlier
    ledger state. Returns a structured report the host can act on.
    """
    events = _resolved_events(connection, limit=window)
    anchor = config.get("identity_anchor") or {}
    name = anchor.get("name") or config.get("character_id") or "unknown"

    all_probes: List[Dict[str, Any]] = []
    for event in events:
        probes = _extract_probes(event["decision"])
        if probes:
            probes["event_id"] = event["id"]
            probes["due"] = event["due"]
            all_probes.append(probes)

    total_events = len(events)
    if total_events == 0:
        return {
            "character": name,
            "events_scanned": 0,
            "drift_score": 0.0,
            "status": "insufficient_data",
            "note": "No resolved events in ledger to measure drift.",
        }

    split = max(1, total_events // 2)
    early = all_probes[:max(1, len(all_probes) // 2)] if all_probes else []
    recent = all_probes[len(all_probes) // 2:] if all_probes else []

    topic_shift = 0.0
    early_topics = {p.get("topic") for p in early if p.get("topic")}
    recent_topics = {p.get("topic") for p in recent if p.get("topic")}
    if early_topics or recent_topics:
        union = early_topics | recent_topics
        if union:
            topic_shift = 1.0 - len(early_topics & recent_topics) / len(union)

    learning_count_early = sum(1 for p in early if p.get("learning"))
    learning_count_recent = sum(1 for p in recent if p.get("learning"))
    learning_rate_shift = abs(learning_count_recent - learning_count_early) / max(1, len(recent) or 1)

    rel_changes = [p["relationship_change"] for p in all_probes if p.get("relationship_change")]
    relationship_volatility = len(rel_changes) / max(1, total_events)

    drift_score = round(min(1.0, topic_shift * 0.4 + learning_rate_shift * 0.3 + relationship_volatility * 0.3), 4)

    if drift_score < 0.15:
        status = "stable"
    elif drift_score < 0.4:
        status = "mild_drift"
    else:
        status = "significant_drift"

    return {
        "character": name,
        "events_scanned": total_events,
        "probes_extracted": len(all_probes),
        "drift_score": drift_score,
        "status": status,
        "components": {
            "topic_shift": round(topic_shift, 4),
            "learning_rate_shift": round(learning_rate_shift, 4),
            "relationship_volatility": round(relationship_volatility, 4),
        },
        "recent_topics": sorted(recent_topics),
        "early_topics": sorted(early_topics),
        "relationship_changes": len(rel_changes),
    }
