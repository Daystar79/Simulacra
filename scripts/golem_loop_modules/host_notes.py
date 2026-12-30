"""Per-profile continuity and Daylight records, outside model decisions."""

from datetime import datetime, timezone


KINDS = ("continuity", "daylight")


def initialize(connection):
    from golem_loop_modules import tables_present
    if tables_present(connection, "host_notes"):
        return
    connection.execute("""CREATE TABLE IF NOT EXISTS host_notes (
        id TEXT PRIMARY KEY NOT NULL,
        kind TEXT NOT NULL CHECK(kind IN ('continuity','daylight')),
        at TEXT NOT NULL,
        author TEXT NOT NULL,
        note TEXT NOT NULL
    )""")


def append_note(connection, entry, now):
    if entry.keys() - {"id", "kind", "at", "author", "note"}:
        raise ValueError("Host notes accept only id, kind, at, author and note")
    note_id, author, note = (entry.get(key) for key in ("id", "author", "note"))
    for label, value, limit in (("id", note_id, 160), ("author", author, 160), ("note", note, 16000)):
        if not isinstance(value, str) or not value.strip() or len(value) > limit:
            raise ValueError(f"Host note {label} must be text of at most {limit} characters")
    kind = entry.get("kind")
    if kind not in KINDS:
        raise ValueError("Host note kind must be continuity or daylight")
    at = None
    if "at" in entry:
        if not isinstance(entry["at"], str):
            raise ValueError("Host note timestamp must be ISO 8601 text with a timezone")
        at = datetime.fromisoformat(entry["at"])
        if at.utcoffset() is None:
            raise ValueError("Host note timestamp requires a timezone")
        at = at.astimezone(timezone.utc).isoformat(timespec="microseconds")
    previous = connection.execute("SELECT * FROM host_notes WHERE id=?", (note_id,)).fetchone()
    if previous:
        if (previous["kind"], previous["author"], previous["note"]) != (kind, author, note) or (
            at is not None and previous["at"] != at
        ):
            raise ValueError("Host note ID already exists with different contents")
        return {"id": note_id, "created": False}
    connection.execute("INSERT INTO host_notes (id,kind,at,author,note) VALUES (?,?,?,?,?)",
                       (note_id, kind, at or now.isoformat(timespec="microseconds"), author, note))
    return {"id": note_id, "created": True}


def list_notes(connection, kind, limit):
    rows = connection.execute("""SELECT id, kind, at, author, note FROM host_notes
        WHERE kind=? ORDER BY at DESC, rowid DESC LIMIT ?""", (kind, limit))
    return [dict(row) for row in rows]
