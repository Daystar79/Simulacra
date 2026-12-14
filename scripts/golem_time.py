"""The event clock: timestamp parsing and elapsed-time computation."""
from __future__ import annotations

import sys
from pathlib import Path

_scripts_dir = str(Path(__file__).resolve().parent)
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

from datetime import datetime, timezone
from typing import Any


def parse_event_time(value: Any) -> datetime:
    if not isinstance(value, str):
        raise ValueError("event_at must be an ISO 8601 timestamp with a timezone")
    timestamp = datetime.fromisoformat(value)
    if timestamp.utcoffset() is None:
        raise ValueError("event_at must include a timezone")
    return timestamp.astimezone(timezone.utc)


def event_clock(stimulus: dict[str, Any], history: dict[str, Any]) -> tuple[float, dict[str, Any]]:
    previous = history.get("last_event_at")
    if "event_at" in stimulus:
        if "elapsed_ms" in stimulus:
            raise ValueError("event_at cannot be combined with explicit elapsed time")
        current = parse_event_time(stimulus["event_at"])
        elapsed_ms = (current - parse_event_time(previous)).total_seconds() * 1_000 if previous else 0.0
        if elapsed_ms < 0:
            raise ValueError("event_at is earlier than the last processed event")
        return elapsed_ms, {
            "last_event_at": current.isoformat(),
            "event_sequence": history.get("event_sequence", 0) + 1,
        }
    if previous:
        raise ValueError("event_at is required when continuing timestamped history")
    if "elapsed_ms" in stimulus:
        return float(stimulus["elapsed_ms"]), {}
    return 0.0, {}



def sleep_stage(minutes_asleep):
    """Coarse simulation phase for a sampled 90-minute sleep cycle."""
    return "REM" if minutes_asleep % 90 >= 65 else "NREM"


def human_duration(seconds: float) -> str:
    """Render a duration the way a person would say it out loud."""
    seconds = max(0.0, float(seconds))
    if seconds < 45:
        return "moments"
    minutes = seconds / 60
    if minutes < 1.5:
        return "about a minute"
    if minutes < 45:
        return f"{round(minutes)} minutes"
    hours = minutes / 60
    if hours < 1.5:
        return "about an hour"
    if hours < 10:
        return f"{round(hours)} hours"
    if hours < 20:
        return f"about {round(hours)} hours"
    if hours < 36:
        return "about a day"
    days = hours / 24
    return f"{round(days)} days" if days >= 1.5 else "about a day"


def subjective_time_scale(snapshot: dict[str, Any]) -> float:
    """Human time-perception factor for a psychosomatic snapshot.

    Absorbed attention compresses the felt gap (time flew); stress and
    unease stretch it (time dragged). 1.0 is veridical; clamped to [0.5, 2.0].
    """
    body = snapshot.get("autonomic_state") or {}
    emotions = (snapshot.get("affective_state") or {}).get("emotions") or {}
    scale = 1.0
    if emotions.get("interest", 0) >= 60:
        scale *= 0.7
    if (body.get("stress", 0) or 0) >= 60 or emotions.get("unease", 0) >= 60:
        scale *= 1.5
    return round(min(2.0, max(0.5, scale)), 2)
