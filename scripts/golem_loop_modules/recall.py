"""Persistent cue lookup and salience for one character's memories."""
import json
import re
import zlib
from datetime import datetime, timezone

RECENT_MEMORY_DAYS = 14

STOPWORDS = set("""
about after again before being between could first from have into just like make more
only other over same some still than that their them then there these they this those
through under very what when where which while with would should remember recalling
recalled yesterday today tomorrow earlier later always really think thought know going
said told asked something anything everything nothing someone anyone everyone here
doing done having been were will might want wanted need needed feel felt
""".split())


def content_terms(text):
    """Normalize light word variation without making up semantic matches."""
    words = set(re.findall(r"[^\W_]{3,}", text.casefold()))
    return {
        word[:-1] if len(word) >= 5 and word.endswith("s") and not word.endswith(("ss", "us", "is"))
        else word
        for word in words - STOPWORDS
    }


def cue_occurs(cue: str, text: str) -> bool:
    """Match a normalized cue at word boundaries in normalized text."""
    return re.search(rf"(?<!\w){re.escape(cue)}(?!\w)", text) is not None


def key_point(summary, limit=160):
    sentence = re.split(r"(?<=[.!?])\s+|\n", summary.strip(), maxsplit=1)[0]
    if len(sentence) <= limit:
        return sentence
    return sentence[:limit - 1].rsplit(" ", 1)[0] + "…"


def retention_fields(entry):
    result = {}
    for field in ("emotional_intensity", "physical_intensity"):
        if field not in entry:
            continue
        weight = entry[field]
        if type(weight) is not int or not 0 <= weight <= 100:
            raise ValueError(f"Memory {field} must be an integer from 0 to 100")
        result[field] = weight
    if "remember_by_choice" in entry:
        if type(entry["remember_by_choice"]) is not bool:
            raise ValueError("Memory remember_by_choice must be boolean")
        result["remember_by_choice"] = entry["remember_by_choice"]
    if "key_point" in entry:
        point = entry["key_point"]
        if not isinstance(point, str) or not 1 <= len(point.strip()) <= 240:
            raise ValueError("Memory key_point must contain 1–240 characters")
        result["key_point"] = point.strip()
    return result


def physical_intensity(body):
    """Salience of the strongest registered sensation at encoding."""
    regional = (level for sensations in body.get("somatic_map", {}).values() for level in sensations.values())
    return max(body.get("physical_pain", 0), body.get("physical_pleasure", 0),
               body.get("sexual_pleasure", 0),
               body.get("social_comfort", 0), body.get("playful_stimulation", 0), body.get("visceral_comfort", 0),
               body.get("musculoskeletal_soreness", 0), body.get("ocular_fatigue", 0), body.get("headache", 0),
               max(regional, default=0))


def index_memory_terms(db, ident, summary, point, cues):
    terms = content_terms(" ".join([summary, point, *cues]))
    db.executemany("INSERT INTO memory_terms (term, memory_id) VALUES (?, ?)",
                   ((term, ident) for term in sorted(terms)))


def ensure_memory_terms(db):
    if db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='memory_terms'").fetchone():
        return
    db.execute("""CREATE TABLE memory_terms (
        term TEXT NOT NULL, memory_id TEXT NOT NULL, PRIMARY KEY (term, memory_id)
    ) WITHOUT ROWID""")
    db.execute("CREATE INDEX memory_terms_by_id ON memory_terms(memory_id)")
    for ident, summary, point, cues in db.execute("""
        SELECT c.id, c.summary, c.point,
               (SELECT json_group_array(cue) FROM memory_cues WHERE memory_id=c.id)
        FROM recall_cards c
    """):
        index_memory_terms(db, ident, summary, point, json.loads(cues))


def index_entry(db, entry, source, recorded):
    ident = entry["id"]
    point = entry.get("key_point") or key_point(entry["summary"])
    db.execute("DELETE FROM memory_cues WHERE memory_id=?", (ident,))
    db.execute("DELETE FROM memory_terms WHERE memory_id=?", (ident,))
    db.execute("""INSERT OR REPLACE INTO recall_cards
        (id,source,kind,summary,point,emotional_intensity,recorded,physical_intensity,remember_by_choice) VALUES(?,?,?,?,?,?,?,?,?)""",
        (ident, source, entry["kind"], entry["summary"], point,
         entry.get("emotional_intensity", 50), recorded, entry.get("physical_intensity", 0), entry.get("remember_by_choice", False)))
    rows = []
    for cue in entry["cues"]:
        cue = cue.strip().casefold()
        if cue:
            words = re.findall(r"\w+", cue)
            anchor = max(words, key=len) if words else cue[0]
            rows.append((ident, cue, anchor))
    db.executemany("INSERT OR IGNORE INTO memory_cues VALUES(?,?,?)", rows)
    index_memory_terms(db, ident, entry["summary"], point, [row[1] for row in rows])


def ensure_schema(db):
    from golem_loop_modules import tables_present
    # Fast path: one probe instead of a sqlite_master check plus PRAGMA plus
    # a nested ensure on every recall. Column probes keep the legacy column
    # migration working.
    if tables_present(db, "recall_cards", "memory_cues", "authored_recall_version", "notebook",
                      "cue_anchors", "cue_matches", "memory_terms", "memory_terms_by_id") and db.execute(
        "SELECT count(*) FROM pragma_table_info('recall_cards') "
        "WHERE name IN ('physical_intensity','remember_by_choice')"
    ).fetchone()[0] == 2:
        return
    if db.execute("SELECT 1 FROM sqlite_master WHERE name='recall_cards'").fetchone():
        columns = {r[1] for r in db.execute("PRAGMA table_info(recall_cards)")}
        for name in ("physical_intensity", "remember_by_choice"):
            if name not in columns:
                db.execute(f"ALTER TABLE recall_cards ADD COLUMN {name} INTEGER NOT NULL DEFAULT 0")
                db.execute("DELETE FROM authored_recall_version")
    else:
        db.execute("""CREATE TABLE recall_cards(id TEXT PRIMARY KEY, source TEXT, kind TEXT,
            summary TEXT, point TEXT, emotional_intensity INTEGER, recorded REAL, physical_intensity INTEGER DEFAULT 0, remember_by_choice INTEGER DEFAULT 0)""")
        db.execute("""CREATE TABLE memory_cues(memory_id TEXT, cue TEXT, anchor TEXT,
            PRIMARY KEY(memory_id,cue))""")
        db.execute("CREATE INDEX cue_anchors ON memory_cues(anchor,cue)")
        db.execute("CREATE INDEX cue_matches ON memory_cues(cue,memory_id)")
        db.execute("CREATE TABLE authored_recall_version(id INTEGER PRIMARY KEY, stamp TEXT)")
        db.execute("CREATE TABLE notebook(event_id TEXT PRIMARY KEY, at TEXT, note TEXT, searchable TEXT)")
    ensure_memory_terms(db)
    has_events = db.execute("SELECT 1 FROM sqlite_master WHERE name='events'").fetchone()
    # Older saves used wall time for created_at. Prefer the event's scene clock.
    timestamp = "CASE WHEN typeof(m.created_at) IN ('integer','real') THEN m.created_at ELSE unixepoch(m.created_at) END"
    query = (f"SELECT m.*,coalesce(e.due,{timestamp}) AS recorded, "
             "coalesce(json_extract(e.request,'$.emotional_intensity'),json_extract(e.request,'$.tick.psychosomatic_snapshot.affective_state.emotional_intensity')) AS intensity FROM memories m "
             "LEFT JOIN events e ON e.id=m.event_id" if has_events else
             f"SELECT m.*,{timestamp} AS recorded,NULL AS intensity FROM memories m")
    for row in db.execute(query):
        index_entry(db, {**dict(row), "emotional_intensity": row["intensity"] if row["intensity"] is not None else 50, "cues": json.loads(row["cues"])}, "stored", row["recorded"])


def sync_authored(db, memories, stamp):
    prior = db.execute("SELECT stamp FROM authored_recall_version WHERE id=1").fetchone()
    if prior and prior[0] == stamp:
        return
    db.execute("DELETE FROM memory_cues WHERE memory_id IN (SELECT id FROM recall_cards WHERE source='yaml')")
    db.execute("DELETE FROM memory_terms WHERE memory_id IN (SELECT id FROM recall_cards WHERE source='yaml')")
    db.execute("DELETE FROM recall_cards WHERE source='yaml'")
    stored = {r[0] for r in db.execute("SELECT id FROM memories")}
    for kind in ("detailed", "footnote", "dream"):
        for entry in memories.get(kind) or []:
            if (isinstance(entry, dict) and isinstance(entry.get("id"), str)
                    and isinstance(entry.get("summary"), str) and entry["id"] not in stored):
                recorded = datetime.fromisoformat(entry["at"]).timestamp() if entry.get("at") else None
                index_entry(db, {**entry, "kind": kind, "cues": entry.get("cues") or []}, "yaml", recorded)
    db.execute("INSERT OR REPLACE INTO authored_recall_version VALUES(1,?)", (stamp,))


def ranked(db, haystack, explicit, at, limit, *, sensory_cues=()):
    if not haystack and not explicit and not sensory_cues:
        return []
    terms = content_terms(" ".join([haystack, *explicit]))
    anchors = set(re.findall(r"\w+|[^\w\s]", haystack))
    now = datetime.fromisoformat(at).timestamp() if at else datetime.now(timezone.utc).timestamp()
    rows = db.execute("""
        WITH overlap AS (
            SELECT memory_id, count(*) AS shared FROM memory_terms
            WHERE term IN (SELECT value FROM json_each(:terms))
            GROUP BY memory_id
        ), candidates AS (
            SELECT memory_id FROM overlap WHERE shared >= 2
            UNION SELECT memory_id FROM memory_cues
                WHERE anchor IN (SELECT value FROM json_each(:anchors))
            UNION SELECT memory_id FROM memory_cues
                WHERE cue IN (SELECT value FROM json_each(:explicit))
            UNION SELECT memory_id FROM memory_terms
                WHERE term IN (SELECT value FROM json_each(:sensory_terms))
        )
        SELECT c.*, max(emotional_intensity,physical_intensity,85*remember_by_choice) AS strength,
               max(0,(:now - recorded)/86400.0) AS days, coalesce(o.shared, 0) AS overlap,
               (SELECT json_group_array(cue) FROM memory_cues WHERE memory_id=c.id) AS cues
        FROM candidates JOIN recall_cards c ON c.id=candidates.memory_id
        LEFT JOIN overlap o ON o.memory_id=c.id
        ORDER BY strength DESC, recorded DESC, c.rowid DESC
    """, {"now": now, "terms": json.dumps(sorted(terms)), "anchors": json.dumps(sorted(anchors)),
          "explicit": json.dumps(sorted(explicit)),
          "sensory_terms": json.dumps(sorted(content_terms(" ".join(sensory_cues))))})
    matches = []
    for row in rows:
        cues = json.loads(row["cues"])
        requested = any(cue in explicit for cue in cues)
        sensed = any(cue_occurs(cue, row["summary"].casefold()) for cue in sensory_cues)
        exact = requested or sensed or any(cue_occurs(cue, haystack) for cue in cues)
        overlap = row["overlap"]
        if exact or overlap >= 2:
            matches.append(((requested or sensed, overlap + int(exact)), row, exact))
    matches.sort(key=lambda match: match[0], reverse=True)
    result = []
    for _, row, exact in matches[:limit]:
        brief = not exact or (
            (row["days"] is None or row["days"] >= RECENT_MEMORY_DAYS) and row["strength"] < 80
        )
        result.append({"id": row["id"], "kind": row["kind"],
                       "summary": row["point"] if brief else row["summary"],
                       "emotional_intensity": row["emotional_intensity"],
                       "physical_intensity": row["physical_intensity"], "remember_by_choice": bool(row["remember_by_choice"]),
                       "strength": row["strength"],
                       "at": datetime.fromtimestamp(row["recorded"], timezone.utc).isoformat() if row["recorded"] is not None else None,
                       **({"detail": "key_point"} if brief else {})})
    return result


def compress_old_memories(db, *, at=None, days=RECENT_MEMORY_DAYS):
    """Gist stored memories older than the recent window, archiving the full text.

    Mirrors the serving rule in ranked(): beyond `days`, memories with strength
    below 80 are surfaced as their key point anyway, so the full summary moves to
    a lossless zlib archive (memory_archive) and the live row keeps the gist.
    Cues and search terms stay indexed, so recall still finds the memory and the
    served content is unchanged. Strong memories (strength >= 80) keep full text.
    """
    db.execute("""CREATE TABLE IF NOT EXISTS memory_archive (
        memory_id TEXT PRIMARY KEY, compressed BLOB NOT NULL)""")
    now = datetime.fromisoformat(at).timestamp() if at else datetime.now(timezone.utc).timestamp()
    cutoff = now - days * 86400
    rows = db.execute("""SELECT id, summary, recorded, emotional_intensity, physical_intensity,
                         remember_by_choice FROM recall_cards
                         WHERE recorded IS NOT NULL AND recorded < ?""", (cutoff,)).fetchall()
    compressed = 0
    bytes_saved = 0
    has_memories = db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='memories'").fetchone()
    for row in rows:
        strength = max(row["emotional_intensity"], row["physical_intensity"],
                       85 * bool(row["remember_by_choice"]))
        if strength >= 80:
            continue
        point = key_point(row["summary"])
        if point == row["summary"]:
            continue
        db.execute("INSERT OR REPLACE INTO memory_archive VALUES (?, ?)",
                   (row["id"], zlib.compress(row["summary"].encode("utf-8"), level=9)))
        db.execute("UPDATE recall_cards SET summary=?, point=? WHERE id=?", (point, point, row["id"]))
        if has_memories:
            db.execute("UPDATE memories SET summary=? WHERE id=?", (point, row["id"]))
        bytes_saved += max(0, len(row["summary"].encode("utf-8")) - len(point.encode("utf-8")))
        compressed += 1
    return {"candidates": len(rows), "compressed": compressed, "bytes_saved": bytes_saved,
            "note": "Full text stays retrievable from memory_archive (zlib); run VACUUM after a backup to reclaim file space"}


def use_notebook(db, command, event_id, at):
    if not isinstance(command, dict) or set(command) not in ({"write"}, {"read"}):
        raise ValueError("notebook requires either write (note text) or read (search text)")
    if "write" in command:
        note = command["write"]
        if not isinstance(note, str) or not note.strip() or len(note) > 4000:
            raise ValueError("Notebook entry must contain 1–4000 characters")
        db.execute("INSERT INTO notebook VALUES(?,?,?,?)", (event_id, at, note, note.casefold()))
        return None
    query = command["read"]
    if not isinstance(query, str) or len(query) > 200:
        raise ValueError("Notebook search must be text of at most 200 characters")
    rows = db.execute("""SELECT event_id,at,note FROM notebook WHERE instr(searchable,?)>0
        ORDER BY at DESC,rowid DESC LIMIT 5""", (query.strip().casefold(),))
    return {"query": query, "entries": [dict(row) for row in rows]}
