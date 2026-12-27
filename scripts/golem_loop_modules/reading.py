"""Reading shelf: real book text delivered into turns during a reading activity.

Narration is not reading. A character reads a book on the shelf by running a
duration activity with kind "reading" whose data names the book (data.book =
shelf id, or a topic/action naming the title). While that activity is active,
each prepared turn carries the next chunk of the actual text in
``request["reading"]``, and the bookmark stored in the runtime config advances
only when a turn that carried a chunk resolves — a passage is "read" exactly
when it was delivered and decided on, never when it was merely mentioned.
"""

from __future__ import annotations

import json
import re
import sys
from functools import lru_cache
from pathlib import Path

_scripts_dir = str(Path(__file__).resolve().parents[1])
if _scripts_dir not in sys.path:
    sys.path.insert(0, _scripts_dir)

DEFAULT_CHUNK_WORDS = 900
MIN_CHUNK_WORDS = 100
MAX_CHUNK_WORDS = 5000

SHELF_GUIDANCE = (
    "These books are really available to read. To read one, start (or continue) a duration "
    "activity with kind 'reading' and data.book set to the book's id. While that activity "
    "runs, each turn includes the next passage of the actual text as 'reading'. Your place "
    "is kept for you and advances only when a turn carrying a passage is resolved. Ground "
    "learning and memories about a book in passages you were actually given."
)


def _key(value):
    return re.sub(r"[^a-z0-9]+", " ", str(value).casefold()).strip()


@lru_cache(maxsize=16)
def _book_chunks(path, mtime_ns, size, chunk_words):
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    tokens = list(re.finditer(r"\S+", text))
    if not tokens:
        return (), 0
    chunks = []
    for start in range(0, len(tokens), chunk_words):
        end = min(start + chunk_words, len(tokens))
        chunks.append(text[tokens[start].start():tokens[end - 1].end()])
    return tuple(chunks), len(tokens)


def _library_root(config):
    """Base directory for shelf paths: the configured library root, if any."""
    root = (config.get("reading") or {}).get("library_root")
    return Path(root) if isinstance(root, str) and root else None


def _resolve_book_path(config, book):
    """Resolve a shelf entry to an existing file.

    Relative paths resolve against the configured library root. A stored
    absolute path that no longer exists (host migration to a different
    workspace root) is re-anchored onto the library root by file name before
    giving up; None means the book is unavailable, never a crash.
    """
    raw = Path(book["path"])
    candidates = []
    if raw.is_absolute():
        candidates.append(raw)
        root = _library_root(config)
        if root is not None:
            candidates.append(root / raw.name)
    else:
        root = _library_root(config)
        candidates.append(root / raw if root is not None else raw)
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    return None


def _chunks_for(config, book):
    """(chunks, word count) for a shelf book, or None when its file is unavailable."""
    path = _resolve_book_path(config, book)
    if path is None:
        return None
    stat = path.stat()
    return _book_chunks(str(path), stat.st_mtime_ns, stat.st_size, book["chunk_words"])


def configure(db, config, settings, now):
    """Register (or replace) the reading shelf for this profile."""
    if not config.get("character_id"):
        raise ValueError("Reading configuration requires a stable character ID")
    if set(settings) - {"books", "library_root"}:
        raise ValueError("Unknown reading configuration field")
    root = settings.get("library_root")
    if root is None:
        # Default base dir: the character directory holding this runtime database.
        root = str(Path(db.execute("PRAGMA database_list").fetchone()["file"]).parent)
    if not isinstance(root, str) or not Path(root).is_dir():
        raise ValueError(f"library_root is not a directory: {root}")
    books = settings.get("books")
    if not isinstance(books, list) or not books:
        raise ValueError("Reading configuration requires a nonempty books list")
    shelf = {}
    for entry in books:
        if not isinstance(entry, dict) or set(entry) - {"id", "title", "path", "chunk_words"}:
            raise ValueError("Each book requires id, title and path, and may set chunk_words")
        book_id = entry.get("id")
        title = entry.get("title")
        path = entry.get("path")
        if not isinstance(book_id, str) or not _key(book_id):
            raise ValueError("Book id must be nonempty text")
        if book_id in shelf:
            raise ValueError(f"Duplicate book id: {book_id}")
        if not isinstance(title, str) or not title.strip():
            raise ValueError("Book title must be nonempty text")
        if not isinstance(path, str) or not path.strip():
            raise ValueError("Each book requires a nonempty path")
        candidate = Path(path)
        if not candidate.is_absolute():
            candidate = Path(root) / candidate
        if not candidate.is_file():
            raise ValueError(f"Book path is not a readable file: {path}")
        chunk_words = entry.get("chunk_words", DEFAULT_CHUNK_WORDS)
        if type(chunk_words) is not int or not MIN_CHUNK_WORDS <= chunk_words <= MAX_CHUNK_WORDS:
            raise ValueError(f"chunk_words must be from {MIN_CHUNK_WORDS} to {MAX_CHUNK_WORDS}")
        shelf[book_id] = {"id": book_id, "title": title.strip(), "path": path,
                          "chunk_words": chunk_words}
    previous = (config.get("reading") or {}).get("progress") or {}
    progress = {book_id: previous[book_id] for book_id in shelf if book_id in previous}
    config["reading"] = {"books": shelf, "progress": progress, "library_root": root}
    db.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return {"status": "configured", "shelf": shelf_payload(config)}


def shelf_payload(config):
    """The shelf as the decider sees it: books, progress, and how reading works."""
    reading = config.get("reading") or {}
    books = reading.get("books") or {}
    if not books:
        return None
    progress = reading.get("progress") or {}
    listing = []
    for book in books.values():
        resolved = _chunks_for(config, book)
        state = progress.get(book["id"]) or {}
        next_chunk = state.get("next_chunk", 0)
        if resolved is None:
            listing.append({
                "id": book["id"], "title": book["title"], "available": False,
                "next_chunk": next_chunk, "finished": bool(state.get("finished")),
                "warning": f"book file not found: {book['path']}",
            })
            continue
        chunks, words = resolved
        listing.append({
            "id": book["id"], "title": book["title"], "available": True,
            "words_total": words, "chunks_total": len(chunks),
            "next_chunk": next_chunk,
            "finished": bool(state.get("finished")) or next_chunk >= len(chunks),
        })
    return {"books": listing, "guidance": SHELF_GUIDANCE}


def book_for_activity(config, activity):
    """Resolve the shelf book a running activity is reading, if any."""
    if not isinstance(activity, dict):
        return None
    books = (config.get("reading") or {}).get("books") or {}
    if not books:
        return None
    data = activity.get("data") or {}
    named = data.get("book")
    if isinstance(named, str) and named.strip():
        wanted = _key(named)
        for book in books.values():
            if wanted in (_key(book["id"]), _key(book["title"])):
                return book
        return None
    if _key(activity.get("kind") or "") != "reading":
        return None
    haystack = " ".join(str(data.get(field)) for field in ("topic", "action")
                        if isinstance(data.get(field), str))
    haystack = _key(haystack)
    if not haystack:
        return None
    for book in books.values():
        if _key(book["title"]) in haystack or _key(book["id"]) in haystack:
            return book
    return None


def chunk_for(config, activity, *, sleeping=False):
    """The next passage for a live reading activity, or None."""
    if sleeping:
        return None
    book = book_for_activity(config, activity)
    if book is None:
        return None
    resolved = _chunks_for(config, book)
    if resolved is None:
        # Degrade gracefully: a structured warning, not a crashed tick.
        return {"book": book["id"], "title": book["title"], "unavailable": True,
                "warning": f"book file not found: {book['path']}"}
    chunks, words = resolved
    state = (config.get("reading") or {}).get("progress", {}).get(book["id"]) or {}
    next_chunk = state.get("next_chunk", 0)
    if next_chunk >= len(chunks):
        return {"book": book["id"], "title": book["title"], "finished": True,
                "chunks_total": len(chunks), "words_total": words}
    return {"book": book["id"], "title": book["title"],
            "chunk_index": next_chunk, "chunks_total": len(chunks),
            "words_total": words,
            "position": f"passage {next_chunk + 1} of {len(chunks)}",
            "text": chunks[next_chunk]}


def advance_progress(connection, config, request, now):
    """Move the bookmark past a passage whose turn has resolved.

    Called from resolve(); the request is the stored packet for the event being
    decided, so a passage counts as read exactly once, on its own turn.
    """
    carried = request.get("reading")
    if not isinstance(carried, dict) or "chunk_index" not in carried:
        return False
    reading = config.get("reading") or {}
    books = reading.get("books") or {}
    book = books.get(carried.get("book"))
    if book is None:
        return False
    progress = dict(reading.get("progress") or {})
    state = dict(progress.get(book["id"]) or {})
    next_chunk = max(state.get("next_chunk", 0), carried["chunk_index"] + 1)
    state["next_chunk"] = next_chunk
    state["finished"] = next_chunk >= carried.get("chunks_total", next_chunk)
    state["updated_at"] = now.isoformat()
    progress[book["id"]] = state
    reading["progress"] = progress
    config["reading"] = reading
    connection.execute("UPDATE runtime SET data=? WHERE id=1", (json.dumps(config),))
    return True
