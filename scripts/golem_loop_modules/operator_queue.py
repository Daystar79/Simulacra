"""Durable operator queue-tracking and audit records, outside character decisions.

Mirrors Rust `simulacra_loop::operator_queue` so parked events, failure counts,
and explicit operator `retry` / `clear` actions survive kills/restarts without
mutating the `events` ledger, marking turns resolved, or inventing replies.
"""

from __future__ import annotations

import sqlite3
from datetime import datetime, timezone
from typing import Any, Dict, Optional


def _fmt_now(now: Optional[datetime] = None) -> str:
    dt = now or datetime.now(timezone.utc)
    return dt.astimezone(timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z")


def initialize(conn: sqlite3.Connection) -> None:
    from golem_loop_modules import tables_present
    if tables_present(conn, "operator_queue_state", "operator_actions"):
        return
    conn.executescript(
        """
        CREATE TABLE IF NOT EXISTS operator_queue_state (
            event_id TEXT PRIMARY KEY NOT NULL,
            failures INTEGER NOT NULL DEFAULT 0,
            parked INTEGER NOT NULL DEFAULT 0,
            last_stage TEXT NOT NULL DEFAULT '',
            last_error TEXT NOT NULL DEFAULT '',
            last_job_id TEXT,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS operator_actions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            action TEXT NOT NULL,
            event_id TEXT,
            actor TEXT NOT NULL,
            reason TEXT NOT NULL,
            last_error TEXT,
            at TEXT NOT NULL
        );
        """
    )


def record_failure(
    conn: sqlite3.Connection,
    event_id: str,
    stage: str,
    error: str,
    job_id: str,
    park_limit: int,
    now: Optional[datetime] = None,
) -> Dict[str, Any]:
    initialize(conn)
    row = conn.execute(
        "SELECT failures FROM operator_queue_state WHERE event_id=?",
        (event_id,),
    ).fetchone()
    failures = (int(row[0]) if row else 0) + 1
    parked = 1 if failures >= max(1, int(park_limit)) else 0
    updated_at = _fmt_now(now)
    conn.execute(
        """
        INSERT INTO operator_queue_state (event_id, failures, parked, last_stage, last_error, last_job_id, updated_at)
        VALUES (?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(event_id) DO UPDATE SET
            failures=excluded.failures,
            parked=excluded.parked,
            last_stage=excluded.last_stage,
            last_error=excluded.last_error,
            last_job_id=excluded.last_job_id,
            updated_at=excluded.updated_at
        """,
        (event_id, failures, parked, stage, error, job_id, updated_at),
    )
    return {
        "event_id": event_id,
        "failures": failures,
        "parked": bool(parked),
        "last_stage": stage,
        "last_error": error,
        "last_job_id": job_id,
        "updated_at": updated_at,
    }


def record_success(conn: sqlite3.Connection, event_id: str) -> None:
    initialize(conn)
    conn.execute("DELETE FROM operator_queue_state WHERE event_id=?", (event_id,))


def is_parked(conn: sqlite3.Connection, event_id: str) -> bool:
    initialize(conn)
    row = conn.execute(
        "SELECT parked FROM operator_queue_state WHERE event_id=?",
        (event_id,),
    ).fetchone()
    return bool(row[0]) if row else False


def retry_event(
    conn: sqlite3.Connection,
    event_id: str,
    actor: str,
    reason: str,
    now: Optional[datetime] = None,
) -> Dict[str, Any]:
    initialize(conn)
    at = _fmt_now(now)
    row = conn.execute(
        "SELECT last_error FROM operator_queue_state WHERE event_id=?",
        (event_id,),
    ).fetchone()
    last_error = row[0] if row else None
    cur = conn.execute(
        "UPDATE operator_queue_state SET parked=0, updated_at=? WHERE event_id=?",
        (at, event_id),
    )
    conn.execute(
        "INSERT INTO operator_actions (action, event_id, actor, reason, last_error, at) VALUES ('retry', ?, ?, ?, ?, ?)",
        (event_id, actor, reason, last_error, at),
    )
    return {"ok": cur.rowcount > 0, "event_id": event_id, "resolved": False, "at": at}


def clear_parked(
    conn: sqlite3.Connection,
    event_id: Optional[str],
    actor: str,
    reason: str,
    now: Optional[datetime] = None,
) -> Dict[str, Any]:
    initialize(conn)
    at = _fmt_now(now)
    last_error = None
    if event_id is not None:
        row = conn.execute(
            "SELECT last_error FROM operator_queue_state WHERE event_id=?",
            (event_id,),
        ).fetchone()
        last_error = row[0] if row else None
        cur = conn.execute("DELETE FROM operator_queue_state WHERE event_id=?", (event_id,))
    else:
        cur = conn.execute("DELETE FROM operator_queue_state")
    conn.execute(
        "INSERT INTO operator_actions (action, event_id, actor, reason, last_error, at) VALUES ('clear', ?, ?, ?, ?, ?)",
        (event_id, actor, reason, last_error, at),
    )
    return {
        "ok": True,
        "cleared": cur.rowcount,
        "resolved": False,
        "at": at,
        "note": "tracking cleared as explicit operator action; core DB event was NOT marked resolved and no reply was fabricated",
    }


def snapshot(conn: sqlite3.Connection, action_limit: int = 50) -> Dict[str, Any]:
    initialize(conn)
    entries = [
        {
            "event_id": r[0],
            "failures": r[1],
            "parked": bool(r[2]),
            "last_stage": r[3],
            "last_error": r[4],
            "last_job_id": r[5],
            "updated_at": r[6],
        }
        for r in conn.execute(
            "SELECT event_id, failures, parked, last_stage, last_error, last_job_id, updated_at "
            "FROM operator_queue_state ORDER BY updated_at DESC"
        ).fetchall()
    ]
    actions = [
        {
            "id": r[0],
            "action": r[1],
            "event_id": r[2],
            "actor": r[3],
            "reason": r[4],
            "last_error": r[5],
            "at": r[6],
        }
        for r in conn.execute(
            "SELECT id, action, event_id, actor, reason, last_error, at "
            "FROM operator_actions ORDER BY id DESC LIMIT ?",
            (max(1, int(action_limit)),),
        ).fetchall()
    ]
    return {"entries": entries, "tester_actions": actions}
