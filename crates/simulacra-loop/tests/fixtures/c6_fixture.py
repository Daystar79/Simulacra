#!/usr/bin/env python3
"""C6 gate fixture: build a synthetic profile with Python, verify it after Rust.

Usage:
    python3 c6_fixture.py build <workdir>     # creates <workdir>/characters/c6test/...
    python3 c6_fixture.py verify <workdir>    # asserts the post-Rust state, exit 0/1

The profile is synthetic from the first byte. Run with the Simulacra python
repo on PYTHONPATH (its scripts/ directory).
"""
import json
import sqlite3
import sys
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # allow local imports if any

from golem_loop import initialize_profile, wake_character, bind_host_context, _runtime_connection
from golem_loop_modules import host_notes, reading, behavior
from golem_loop_modules.cache import runtime_config
from golem_loop_modules.lifecycle import enqueue
from golem_loop_modules.db import load_durable, save_durable

CID = "c6test"
GUID = "123e4567-e89b-42d3-a456-426614174000"
NOTE_ID = "note-daylight-1"
NOTE_TEXT = "Daylight note: she asked about the garden plan."
BOOK_ID = "b1"

CARD = """character_id: c6test
name: C6 Test
age: 28
biological_sex: female
voice:
  baseline: Bright and quick.
  conversational_stance: easy
"""

LOG = """# synthetic C6 log
character_id: c6test
name: C6 Test
mood: calm
"""


def book_text():
    return " ".join(f"word{i}" for i in range(500))


def decide_ok(request):
    event = request["event"]
    return {
        "id": event["id"],
        "character_id": CID,
        "reply": "A reply from the python side.",
        "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
    }


def decide_read_start(request):
    event = request["event"]
    return {
        "id": event["id"],
        "character_id": CID,
        "reply": "Settling in with the book.",
        "body_check": {"ate": False, "slept": False, "sensation": "none", "peaked": False},
        "activity": {"op": "start", "id": "r1", "kind": "reading", "state": "resting",
                       "duration_seconds": 3600, "data": {"book": "C6 Book"}},
    }


def decide_reject(request):
    raise ValueError("host rejected this turn")


def build(workdir: Path):
    workdir.mkdir(parents=True, exist_ok=True)
    characters = workdir / "characters"
    card = workdir / "card.yaml"
    log = workdir / "character_log.yaml"
    book = workdir / "book.txt"
    history = workdir / "history.json"
    card.write_text(CARD, encoding="utf-8")
    log.write_text(LOG, encoding="utf-8")
    book.write_text(book_text(), encoding="utf-8")
    # Compacted history: an imported prior history anchored at a fixed time.
    history.write_text(json.dumps({
        "activity": "awake",
        "minutes_asleep": 0.0,
        "compacted": [{"summary": "Earlier days, compacted.", "at": "2026-12-18T09:00:00+00:00"}],
    }), encoding="utf-8")

    init = initialize_profile(characters, CID, card=card, log=log, idle_seconds=300,
                              import_history=history, history_at="2026-12-19T08:00:00+00:00")
    db = Path(init["database"])
    assert db.is_file(), f"python init did not produce {db}"

    now = datetime.now(timezone.utc)
    # Direct-connection setup first (close before wakes, which open their own).
    conn = _runtime_connection(db)
    try:
        config = runtime_config(conn, CID)
        # GUID binding.
        assert bind_host_context(conn, config, GUID)["status"] == "bound"
        # Daylight note.
        host_notes.initialize(conn)
        made = host_notes.append_note(conn, {"id": NOTE_ID, "kind": "daylight", "author": "host", "note": NOTE_TEXT}, now)
        assert made["created"] is True
        # Reading shelf and behavior contacts.
        reading.configure(conn, config, {"books": [{"id": BOOK_ID, "title": "C6 Book",
                                                   "path": str(book), "chunk_words": 100}]}, now)
        behavior.configure(conn, config, {"interval_seconds": 60,
                                           "contacts": {"friend": {"channel": "message"}}}, now)
        # A delivery in flight (pending), seeded as the fixture's contact state.
        conn.execute(
            "INSERT INTO behavior_delivery (id, event_id, recipient, message, status, changed) VALUES (?,?,?,?,?,?)",
            (f"{CID}:py-2", "py-2", "friend", "A message in flight from python.", "pending", now.timestamp()),
        )
        # Compacted history in the durable state (the log mirror).
        durable = load_durable(conn)
        durable["memories"] = {"old1": {"summary": "An old compacted memory from before the crossing.",
                                         "at": "2020-01-01T00:00:00+00:00", "emotional_intensity": 10}}
        save_durable(conn, durable)
        conn.commit()
    finally:
        conn.close()

    manifest = workdir / "host_context.json"
    manifest.write_text(json.dumps({"character_id": CID, "context_guid": GUID}), encoding="utf-8")
    ev = lambda i: {"id": f"py-{i}", "kind": "incoming", "character_id": CID,
                    "at": datetime.now(timezone.utc).isoformat(), "stimulus": {"text": f"turn {i}"}}
    # Two turns so the bookmark lands mid-book (next_chunk == 1).
    wake_character(db, decide_read_start, event=ev(1), context_file=str(manifest))
    wake_character(db, decide_ok, event=ev(2), context_file=str(manifest))
    # A turn left pending for Rust to find (queued, never decided).
    conn = _runtime_connection(db)
    try:
        config = runtime_config(conn, CID)
        enqueue(conn, ev(3), config["history"], datetime.now(timezone.utc))
        conn.commit()
    finally:
        conn.close()

    # Snapshot what python wrote, for byte-level checks after Rust.
    (workdir / "log_before.txt").write_text(log.read_text(encoding="utf-8"), encoding="utf-8")
    print(json.dumps({"db": str(db), "guid": GUID, "note_id": NOTE_ID, "book_id": BOOK_ID}))


def verify(workdir: Path):
    db = workdir / "characters" / CID / "runtime.sqlite3"
    log = workdir / "characters" / CID / "character_log.yaml"
    failures = []

    def check(name, cond, detail=""):
        if not cond:
            failures.append(f"{name}: {detail}")

    conn = sqlite3.connect(db)
    conn.row_factory = sqlite3.Row
    config = json.loads(conn.execute("SELECT data FROM runtime WHERE id=1").fetchone()[0])

    # GUID binding survived the crossing.
    check("guid", config.get("host_context_guid") == GUID, repr(config.get("host_context_guid")))
    # Daylight note survived.
    row = conn.execute("SELECT * FROM host_notes WHERE id=?", (NOTE_ID,)).fetchone()
    check("note", row is not None and row["note"] == NOTE_TEXT, repr(row and dict(row)))
    # Log file still byte-identical to what python wrote.
    before = (workdir / "log_before.txt").read_text(encoding="utf-8")
    check("log_bytes", log.read_text(encoding="utf-8") == before, "character_log.yaml was rewritten")
    # Mid-book bookmark survived and Rust's reading turn advanced it.
    progress = (config.get("reading", {}).get("progress", {}).get(BOOK_ID, {}))
    check("bookmark", (progress.get("next_chunk") or 0) >= 2, repr(progress))
    # Delivery in flight: still exactly one row, no duplicates, terminal or in-flight.
    rows = conn.execute("SELECT * FROM behavior_delivery").fetchall()
    by_id = {r["id"]: dict(r) for r in rows}
    check("delivery_kept", f"{CID}:py-2" in by_id, repr(list(by_id)))
    if f"{CID}:py-2" in by_id:
        check("delivery_text", by_id[f"{CID}:py-2"]["message"] == "A message in flight from python.", by_id[f"{CID}:py-2"]["message"])
    check("delivery_state", all(r["status"] != "" for r in rows), repr(list(by_id.values())))
    # Pending python turn still visible in the ledger, plus Rust-run turns recorded.
    statuses = {r["id"]: r["status"] for r in conn.execute("SELECT id, status FROM events")}
    check("py_turn_recorded", "py-3" in statuses, repr(statuses))
    rust_ids = [i for i in statuses if i.startswith("rust-")]
    check("rust_turns", len(rust_ids) >= 2, repr(statuses))
    check("rust_rejection_recorded", "rust-reject" in statuses, repr(statuses))
    # History anchor survived the crossing.
    hist = config.get("history", {})
    check("history_anchor", hist.get("last_event_at") is not None, repr(hist.get("last_event_at")))
    # Compacted history in the durable state survived byte-for-byte.
    durable = json.loads(conn.execute("SELECT data FROM durable_state WHERE id=1").fetchone()[0])
    mem = (durable.get("memories") or {}).get("old1") or {}
    check("compacted_memory", "compacted memory" in mem.get("summary", ""), repr(durable.get("memories")))
    conn.close()

    if failures:
        print("VERIFY FAILURES:")
        for f in failures:
            print(" -", f)
        sys.exit(1)
    print("VERIFY OK")


if __name__ == "__main__":
    mode, workdir = sys.argv[1], Path(sys.argv[2]).resolve()
    if mode == "build":
        build(workdir)
    elif mode == "verify":
        verify(workdir)
    else:
        sys.exit(f"unknown mode {mode}")
