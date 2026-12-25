"""The event clock: timestamp parsing and elapsed-time computation."""
from __future__ import annotations

import sys
from pathlib import Path

_scripts_dir = str(Path(__file__).resolve().parent)
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

from datetime import datetime, timezone
from typing import Any
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError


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



def local_clock(at: datetime, timezone_name: Any) -> dict[str, Any]:
    """The wall clock where the character lives, for the decision packet.

    Elapsed gaps alone cannot tell a character what time of day it is:
    a batch of messages sent minutes apart can describe scenes spanning
    hours, and without a local clock each one reads as "now, and finally."
    ``timezone_name`` is an IANA name (``America/Los_Angeles``) from the
    card's ``timezone`` field or the runtime config. An unknown name is a
    configuration error and raises, rather than silently dropping the clock.
    """
    if not isinstance(timezone_name, str) or not timezone_name.strip():
        raise ValueError("timezone must be an IANA timezone name")
    name = timezone_name.strip()
    try:
        zone = ZoneInfo(name)
    except (ZoneInfoNotFoundError, ValueError) as exc:
        raise ValueError(f"unknown timezone: {name!r}") from exc
    if at.tzinfo is None:
        at = at.replace(tzinfo=timezone.utc)
    local = at.astimezone(zone)
    hour = local.hour
    if hour < 5:
        part_of_day = "night"
    elif hour < 12:
        part_of_day = "morning"
    elif hour < 17:
        part_of_day = "afternoon"
    elif hour < 22:
        part_of_day = "evening"
    else:
        part_of_day = "night"
    return {
        "now_local": local.isoformat(timespec="seconds"),
        "local_weekday": local.strftime("%A"),
        "local_date": local.date().isoformat(),
        "local_time": f"{local.hour % 12 or 12}:{local.minute:02d} {local.strftime('%p')}",
        "timezone": name,
        "part_of_day": part_of_day,
    }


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
