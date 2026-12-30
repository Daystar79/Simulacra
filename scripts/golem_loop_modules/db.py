"""SQLite file locking, schema helpers, path checks, and archive compaction."""

from __future__ import annotations

import errno
import json
import os
import re
import sqlite3
import sys
import time
import zlib
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from golem_loop_modules import behavior
from golem_loop_modules.decision_packet import parse_decision_packet

# Ledger contract: the events table is the append-mostly source of truth.
# Cross-table references to events(id) are by convention (not enforced FKs)
# except request_archive.event_id. Status/request/decision update in place;
# request compaction rewrites events.request in place (original preserved in
# request_archive.compressed). Deletion paths exist for lifecycle transitions.
LEDGER_CONTRACT = {
    "events": {
        "role": "append-mostly ledger; status/request/decision update in place",
        "references_from": [
            "observations.event_id",
            "memories.event_id",
            "activities.start_event_id",
            "activities.due_event_id",
            "activities.end_event_id",
            "notebook.event_id",
            "decision_residue.event_id",
            "request_archive.event_id (enforced FK)",
        ],
    },
    "request_archive": {
        "role": "zlib-compressed originals of compacted events.request; append-only",
    },
}


@contextmanager
def file_lock(lock_path: Path):
    """Cross-platform exclusive file lock released on exit or process termination."""
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+b") as lock:
        if os.name == "nt":
            import msvcrt

            if lock.seek(0, os.SEEK_END) == 0:
                lock.write(b"\0")
                lock.flush()
            lock.seek(0)
            while True:
                try:
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                    break
                except OSError as exc:
                    if exc.errno not in (errno.EACCES, errno.EAGAIN, errno.EDEADLK):
                        raise
                    time.sleep(0.01)
            try:
                yield
            finally:
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(lock, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(lock, fcntl.LOCK_UN)


from golem_loop_modules import host_notes, recall

# Match resolve_relationship_target for both current and legacy event payloads.
_SQL_WHITESPACE = "char(9,10,11,12,13,28,29,30,31,32,133,160,5760,8192,8193,8194,8195,8196,8197,8198,8199,8200,8201,8202,8232,8233,8239,8287,12288)"
_EVENT_SPEAKER = f"""coalesce(
    CASE json_type(input, '$.relationship_target') WHEN 'text'
         THEN nullif(trim(json_extract(input, '$.relationship_target'), {_SQL_WHITESPACE}), '') END,
    CASE json_type(input, '$.stimulus.caller_or_target') WHEN 'text'
         THEN nullif(nullif(trim(json_extract(input, '$.stimulus.caller_or_target'), {_SQL_WHITESPACE}), ''), 'caller') END
)"""
_RESOLVED_INCOMING = "status='resolved' AND json_extract(input,'$.kind')='incoming'"


def ensure_contact_indexes(connection):
    from golem_loop_modules import tables_present
    if tables_present(connection, "incoming_due", "incoming_speaker_due"):
        return
    connection.execute(f"CREATE INDEX IF NOT EXISTS incoming_due ON events(due) WHERE {_RESOLVED_INCOMING}")
    connection.execute(f"""CREATE INDEX IF NOT EXISTS incoming_speaker_due
        ON events(({_EVENT_SPEAKER}),due) WHERE {_RESOLVED_INCOMING}""")


def last_incoming(connection, at, speaker=None):
    condition = f" AND {_EVENT_SPEAKER}=?" if speaker is not None else ""
    args = (at, speaker) if speaker is not None else (at,)
    return connection.execute(f"""SELECT id, due, json_extract(input,'$.topic') AS topic
        FROM events WHERE {_RESOLVED_INCOMING} AND due <= ? {condition}
        ORDER BY due DESC,rowid DESC LIMIT 1""", args).fetchone()


def ensure_activity_schema(connection):
    """Non-destructive migration for persistent runtimes created before activities."""
    from golem_loop_modules import tables_present
    # Fast path: one probe instead of re-running every CREATE per turn. The
    # duration_seconds probe keeps the legacy column migration working.
    if tables_present(connection, "activities", "memories", "memory_log_queue") and connection.execute(
        "SELECT count(*) FROM pragma_table_info('activities') WHERE name='duration_seconds'"
    ).fetchone()[0]:
        return
    connection.execute("""CREATE TABLE IF NOT EXISTS activities (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        status TEXT NOT NULL,
        state TEXT NOT NULL,
        started_at TEXT NOT NULL,
        due_at TEXT NOT NULL,
        duration_seconds INTEGER NOT NULL,
        ended_at TEXT,
        start_event_id TEXT NOT NULL,
        due_event_id TEXT,
        end_event_id TEXT,
        revision INTEGER NOT NULL DEFAULT 1,
        data TEXT NOT NULL DEFAULT '{}'
    )""")
    columns = {row[1] for row in connection.execute("PRAGMA table_info(activities)")}
    if "duration_seconds" not in columns:
        connection.execute("ALTER TABLE activities ADD COLUMN duration_seconds INTEGER NOT NULL DEFAULT 0")
    connection.execute("CREATE INDEX IF NOT EXISTS activity_status_due ON activities(status, due_at)")
    connection.execute("""CREATE TABLE IF NOT EXISTS memories (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        summary TEXT NOT NULL,
        reason TEXT NOT NULL,
        cues TEXT NOT NULL,
        created_at TEXT NOT NULL,
        event_id TEXT
    )""")
    connection.execute("""CREATE TABLE IF NOT EXISTS memory_log_queue (
        id TEXT PRIMARY KEY NOT NULL, entry TEXT NOT NULL
    )""")
    recall.ensure_schema(connection)
    host_notes.initialize(connection)
    behavior.ensure_schema(connection)
    ensure_durable_schema(connection)
    from golem_loop_modules import operator_queue as _opq
    _opq.initialize(connection)
    # Additive only: a new table for decision residue. Existing tables stay as they are.
    from golem_loop_modules import residue
    residue.ensure_schema(connection)
    if connection.execute("SELECT 1 FROM sqlite_master WHERE name='events' AND type='table'").fetchone():
        ensure_contact_indexes(connection)


def ensure_durable_schema(connection):
    """The durable character state lives in the database, not a YAML log:
    evolved snapshot, skills, memories, relational baselines, goal updates."""
    from golem_loop_modules import tables_present
    if tables_present(connection, "durable_state"):
        return
    connection.execute("""CREATE TABLE IF NOT EXISTS durable_state (
        id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL
    )""")


def load_durable(connection) -> dict[str, Any] | None:
    """The durable character state row, or None when never initialized."""
    try:
        row = connection.execute("SELECT data FROM durable_state WHERE id=1").fetchone()
    except sqlite3.OperationalError:
        return None
    return json.loads(row[0]) if row else None


def save_durable(connection, durable: dict[str, Any]) -> None:
    ensure_durable_schema(connection)
    # default=str keeps YAML-imported datetimes (updated_at) serializable.
    connection.execute(
        "INSERT INTO durable_state (id, data) VALUES (1, ?) "
        "ON CONFLICT(id) DO UPDATE SET data=excluded.data",
        (json.dumps(durable, default=str),),
    )


def import_log_yaml(connection, log_path: Path) -> dict[str, Any] | None:
    """One-time migration: seed the database durable state from a legacy YAML
    log when the database has none. The YAML file itself is left untouched."""
    if load_durable(connection) is not None:
        return load_durable(connection)
    if log_path is None or not log_path.is_file():
        return None
    import yaml

    durable = yaml.safe_load(log_path.read_text(encoding="utf-8")) or {}
    if not isinstance(durable, dict):
        raise ValueError("Character log must be a YAML mapping")
    save_durable(connection, durable)
    return durable


def mirror_memories_durable(connection, entries, character_id=None) -> bool:
    """Publish committed memories into the database durable state (the
    replacement for the YAML log mirror)."""
    from golem_memory import add_memory

    durable = load_durable(connection)
    if durable is None:
        durable = {"schema_version": 2, "revision": 0, "memories": {}}
    if character_id is not None and durable.get("character_id") not in (None, character_id):
        raise ValueError("Character ID mismatch when saving the durable state")
    changed = False
    for entry in entries:
        if add_memory(durable, entry):
            changed = True
    if changed:
        # add_memory already bumps revision and updated_at on the durable dict.
        save_durable(connection, durable)
    return changed


def reconcile_memory_stores(connection) -> dict[str, Any]:
    """Detect and repair divergence between the memories table and durable_state.

    The memories table is the ledger-backed store; durable_state.memories is the
    mirrored copy. This returns counts of missing/extra entries and repairs by
    syncing memories into durable_state.
    """
    from golem_memory import add_memory

    durable = load_durable(connection)
    if durable is None:
        durable = {"schema_version": 2, "revision": 0, "memories": {}}
    durable_memories = durable.get("memories", {})

    table_rows = connection.execute(
        "SELECT id, kind, summary, reason, cues, created_at FROM memories"
    ).fetchall()
    table_ids = {row["id"] for row in table_rows}

    durable_ids = set()
    for kind_list in durable_memories.values():
        if isinstance(kind_list, list):
            for entry in kind_list:
                if isinstance(entry, dict) and entry.get("id"):
                    durable_ids.add(entry["id"])

    missing_in_durable = table_ids - durable_ids
    missing_in_table = durable_ids - table_ids

    repaired = 0
    for row in table_rows:
        if row["id"] in missing_in_durable:
            entry = {
                "id": row["id"], "kind": row["kind"], "summary": row["summary"],
                "reason": row["reason"],
                "cues": json.loads(row["cues"]) if row["cues"] else [],
                "at": row["created_at"],
            }
            if add_memory(durable, entry):
                repaired += 1
    if repaired:
        save_durable(connection, durable)

    return {
        "table_entries": len(table_ids),
        "durable_entries": len(durable_ids),
        "missing_in_durable": len(missing_in_durable),
        "missing_in_table": len(missing_in_table),
        "repaired": repaired,
        "in_sync": len(missing_in_durable) == 0 and len(missing_in_table) == 0,
    }


def merge_goal_updates_durable(connection, changes, character_id=None) -> bool:
    """Merge host-approved goal amendments into the database durable state."""
    durable = load_durable(connection)
    if durable is None:
        durable = {"schema_version": 2, "revision": 0, "goal_updates": {}}
    if character_id is not None and durable.get("character_id") not in (None, character_id):
        raise ValueError("Cannot write goal updates to a different character's durable state")
    updates = durable.setdefault("goal_updates", {})
    changed = False
    for goal_id, fields in changes.items():
        existing = updates.setdefault(goal_id, {})
        if isinstance(existing, str):
            existing = updates[goal_id] = {"objective": existing}
        if any(existing.get(key) != value for key, value in fields.items()):
            existing.update(fields)
            changed = True
    if changed:
        durable["revision"] = int(durable.get("revision", 0)) + 1
        durable["updated_at"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
        save_durable(connection, durable)
    return changed


def pending_log_entries(connection):
    return [json.loads(row[0]) for row in connection.execute(
        "SELECT entry FROM memory_log_queue ORDER BY rowid")]


def character_database(characters_dir, character_id):
    """Locate a character under a shared state root without any process-wide active character."""
    if not isinstance(character_id, str) or not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", character_id):
        raise ValueError("Use a lowercase character ID containing letters, digits, underscores or hyphens")
    root = Path(characters_dir).resolve()
    path = root / character_id / "runtime.sqlite3"
    if path.resolve() != path or (path.exists() and path.stat().st_nlink != 1):
        raise ValueError("Character runtime directories and databases must have distinct physical paths")
    return path


def check_character_files(config, card, durable):
    owner = config.get("character_id")
    if owner is None:
        return
    identity = card.get("character_id") or config.get("slug") or (card.get("call_name") or card.get("name") or "").lower()
    if identity != owner:
        raise ValueError(f"Card identity {identity!r} does not match character ID {owner!r}")
    if config.get("log"):
        durable_id = (durable or {}).get("character_id")
        if durable_id is None:
            raise ValueError(f"Durable log must declare character_id: {owner}")
        if durable_id != owner:
            raise ValueError(f"Character ID mismatch between card and durable log: {durable_id!r} != {owner!r}")
    if config["history"].get("character_id") not in (None, owner):
        raise ValueError("Character ID mismatch in runtime history")


def read_decision(path: Path) -> dict[str, Any]:
    return parse_decision_packet(sys.stdin.read() if str(path) == "-" else path.read_text(encoding="utf-8"))


def read_object(path: Path) -> dict[str, Any]:
    value = json.loads(sys.stdin.read() if str(path) == "-" else path.read_text(encoding="utf-8"))
    if not isinstance(value, dict):
        raise ValueError(f"{path} must contain a JSON object")
    return value


def clear_activity_and_archive(connection):
    connection.execute("PRAGMA secure_delete=ON")
    connection.execute("DELETE FROM activities")
    if connection.execute("SELECT 1 FROM sqlite_master WHERE name='host_notes' AND type='table'").fetchone():
        connection.execute("DELETE FROM host_notes")
    if connection.execute("SELECT 1 FROM sqlite_master WHERE name='recall_cards'").fetchone():
        for table in ("recall_cards", "memory_cues", "authored_recall_version", "notebook"):
            connection.execute(f"DELETE FROM {table}")
    if connection.execute("SELECT 1 FROM sqlite_master WHERE name='memory_log_queue'").fetchone():
        connection.execute("DELETE FROM memory_log_queue")
    if connection.execute("SELECT 1 FROM sqlite_master WHERE name='memories' AND type='table'").fetchone():
        connection.execute("DELETE FROM memories")
    if connection.execute("SELECT 1 FROM sqlite_master WHERE name='relationships' AND type='table'").fetchone():
        connection.execute("DELETE FROM relationships")
    for table in ("episode_terms", "memory_terms", "behavior_branches", "behavior_delivery", "behavior_requests"):
        if connection.execute("SELECT 1 FROM sqlite_master WHERE name=? AND type='table'", (table,)).fetchone():
            connection.execute(f"DELETE FROM {table}")
    if connection.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='request_archive'").fetchone():
        connection.execute("DELETE FROM request_archive")


def compact_event_requests(connection, *, apply=False):
    """Losslessly archive resolved/failed requests; never touch active or queued work."""
    connection.execute("""CREATE TABLE IF NOT EXISTS request_archive (
        event_id TEXT PRIMARY KEY, compressed BLOB NOT NULL,
        FOREIGN KEY(event_id) REFERENCES events(id))""")
    rows = connection.execute(
        """SELECT id, request FROM events WHERE status IN ('resolved','failed')
           AND request IS NOT NULL AND id NOT IN (SELECT event_id FROM request_archive)"""
    ).fetchall()
    original = sum(len(row["request"].encode("utf-8")) for row in rows)
    if apply:
        for row in rows:
            data = json.loads(row["request"])
            compressed = zlib.compress(row["request"].encode("utf-8"), level=9)
            connection.execute("INSERT INTO request_archive VALUES (?, ?)", (row["id"], compressed))
            # Keep the evidence used by recalculate_expectations and recent_events.
            slim = {key: data[key] for key in (
                "at", "assessment", "body_response", "physical_intensity", "behavior_resolution", "behavior_model_ms",
                "sensory_memory_cues",
            ) if key in data}
            intensity = data.get("tick", {}).get("psychosomatic_snapshot", {}).get("affective_state", {}).get("emotional_intensity")
            if intensity is not None:
                slim["emotional_intensity"] = intensity
            connection.execute("UPDATE events SET request=? WHERE id=?",
                               (json.dumps(slim, separators=(",", ":")), row["id"]))
    return {"eligible": len(rows), "request_bytes": original, "archived": apply,
            "note": "Run VACUUM separately after making a database backup to reclaim file space"}


COMPACTION_INTERVAL_HOURS = 48.0


def maybe_compact_database(connection, config, now) -> dict[str, Any] | None:
    """Compress resolved event requests at most once per compaction interval
    (default 48h, host-tunable via config["compaction_interval_hours"]).

    Runs inside the wake transaction; also checkpoints the WAL so the file
    does not grow without bound between VACUUMs. Returns the compaction
    record when it ran, else None."""
    interval = config.get("compaction_interval_hours", COMPACTION_INTERVAL_HOURS)
    if not isinstance(interval, (int, float)) or isinstance(interval, bool) or interval <= 0:
        interval = COMPACTION_INTERVAL_HOURS
    last = config.get("last_compaction_at")
    if last:
        try:
            last_dt = datetime.fromisoformat(str(last))
        except ValueError:
            last_dt = None
        if last_dt is not None and (now - last_dt).total_seconds() < interval * 3600:
            return None
    result = compact_event_requests(connection, apply=True)
    record = {
        "at": now.isoformat(),
        "archived": result["eligible"],
        "request_bytes": result["request_bytes"],
        "interval_hours": interval,
    }
    config["last_compaction_at"] = now.isoformat()
    config["last_compaction"] = record
    try:
        connection.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    except sqlite3.OperationalError:
        pass
    return record


def completed_event(connection, event_id):
    row = connection.execute("""SELECT status, decision,
        json_extract(request, '$.behavior_resolution') AS behavior_resolution,
        json_extract(request, '$.behavior_resolution.status') AS behavior_status,
        json_extract(request, '$.behavior_resolution.action_id') AS world_action_id,
        json_extract(request, '$.behavior_resolution.next_wake_at') AS next_wake_at
        FROM events WHERE id=?""", (event_id,)).fetchone()
    if row is None or row["status"] not in ("resolved", "failed", "cancelled"):
        return None
    decision = json.loads(row["decision"] or "{}")
    receipt = {"id": event_id, "status": row["status"]}
    if row["next_wake_at"]:
        receipt["next_wake_at"] = row["next_wake_at"]
    if row["behavior_resolution"]:
        receipt["behavior_resolution"] = json.loads(row["behavior_resolution"])
    if "error" in decision:
        receipt["error"] = decision["error"]
    reply = decision.get("reply")
    if isinstance(reply, str) and reply.strip() and (row["world_action_id"] or row["behavior_status"] not in ("blocked", "unavailable")):
        receipt["reply"] = decision["reply"]
    return receipt
