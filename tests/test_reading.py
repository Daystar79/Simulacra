"""Reading shelf: passages are delivered during a reading activity and the
bookmark advances only when a turn carrying a passage resolves."""

import json
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts import golem_loop  # noqa: F401  (sets up the scripts path)
from scripts.golem_loop_modules import reading

BODY_CHECK = {"ate": False, "slept": False, "sensation": "none", "peaked": False}


def _runtime_config(connection):
    return json.loads(connection.execute("SELECT data FROM runtime").fetchone()["data"])


class TestReadingShelf(unittest.TestCase):
    def _profile(self, directory):
        book = Path(directory) / "tokens.txt"
        book.write_text(" ".join(f"w{i:03d}" for i in range(250)))
        card = Path(directory) / "character.yaml"
        card.write_text("name: Reader\ncharacter_id: reader_one\nage: 30\ncanon_adult: true\n")
        db = Path(directory) / "runtime.sqlite3"
        start = datetime(2026, 11, 19, 17, tzinfo=timezone.utc)
        golem_loop.initialize_character(db, card, history_at=start.isoformat())
        with golem_loop.transaction(db) as connection:
            config = golem_loop.runtime_config(connection, "reader_one")
            result = reading.configure(connection, config, {"books": [
                {"id": "tokens", "title": "Book of Tokens", "path": str(book), "chunk_words": 100},
            ]}, start)
        self.assertEqual(result["status"], "configured")
        return db, start

    def _turn(self, db, event, decision, at):
        with golem_loop.transaction(db) as connection:
            config = golem_loop.runtime_config(connection)
            golem_loop.enqueue(connection, event, config["history"], at)
            golem_loop.advance(connection, config, at)
            request = golem_loop.pending_request(connection)
            full = {**decision, "id": request["event"]["id"], "character_id": "reader_one",
                    "body_check": BODY_CHECK}
            resolved = golem_loop.resolve(
                connection, full, request["tick"]["next_history"], at)["resolved"]
            self.assertTrue(resolved)
            return request

    def test_bodily_interruption_preserves_unread_passage_until_attention_returns(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            self._turn(db, {"id": "begin", "kind": "world", "at": start.isoformat()}, {
                "activity": {"op": "start", "id": "reading-1", "kind": "reading", "state": "awake",
                             "duration_seconds": 3600, "data": {"book": "tokens"}},
                "focus": "activity:reading-1",
            }, start)
            interrupted_at = start + timedelta(seconds=1)
            request = self._turn(db, {"id": "noise", "kind": "world", "at": interrupted_at.isoformat(),
                                 "stimulus": {"senses": {"hearing": {"intensity": 85, "quality": "sharp"}}}}, {},
                                 interrupted_at)
            self.assertEqual(request["attention"]["current"]["id"], "body:hearing")
            self.assertEqual(request["reading"]["chunk_index"], 0)
            with golem_loop.transaction(db) as connection:
                self.assertFalse(_runtime_config(connection)["reading"]["progress"])
            at = start + timedelta(seconds=2)
            request = self._turn(db, {"id": "return-to-book", "kind": "world", "at": at.isoformat()},
                                 {"focus": "activity:reading-1"}, at)
            self.assertEqual(request["reading"]["chunk_index"], 0)
            with golem_loop.transaction(db) as connection:
                self.assertEqual(_runtime_config(connection)["reading"]["progress"]["tokens"]["next_chunk"], 1)

    def test_passages_delivered_in_order_and_bookmark_advances_on_resolve(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            # Turn 1: she starts reading the book. No passage yet on this turn.
            request = self._turn(
                db,
                {"id": "begin", "kind": "incoming", "at": start.isoformat(),
                 "text": "Time to yourself."},
                {"action": "Settles in to read.",
                 "activity": {"op": "start", "id": "reading-1", "kind": "reading",
                              "state": "awake", "duration_seconds": 3600,
                              "data": {"book": "tokens"}}},
                start)
            self.assertIn("reading_shelf", request)
            self.assertNotIn("reading", request)

            # Turn 2: the first passage rides the packet; resolving moves the bookmark.
            request = self._turn(
                db,
                {"id": "poke-1", "kind": "incoming", "at": (start + timedelta(minutes=5)).isoformat(),
                 "text": "How is the book?"},
                {"action": "Reads the first passage.", "reply": "Slow start."},
                start + timedelta(minutes=5))
            self.assertEqual(request["reading"]["chunk_index"], 0)
            self.assertEqual(request["reading"]["chunks_total"], 3)
            self.assertTrue(request["reading"]["text"].startswith("w000"))
            self.assertTrue(request["reading"]["text"].endswith("w099"))
            with golem_loop.transaction(db) as connection:
                progress = _runtime_config(connection)["reading"]["progress"]["tokens"]
            self.assertEqual(progress["next_chunk"], 1)
            self.assertFalse(progress["finished"])

            # Turns 3-4: passages 2 and 3, then the book is finished.
            for index, offset in ((1, 10), (2, 15)):
                request = self._turn(
                    db,
                    {"id": f"poke-{index + 1}", "kind": "incoming",
                     "at": (start + timedelta(minutes=offset)).isoformat(), "text": "And then?"},
                    {"action": "Reads on."},
                    start + timedelta(minutes=offset))
                self.assertEqual(request["reading"]["chunk_index"], index)
            with golem_loop.transaction(db) as connection:
                progress = _runtime_config(connection)["reading"]["progress"]["tokens"]
            self.assertEqual(progress["next_chunk"], 3)
            self.assertTrue(progress["finished"])

            # Turn 5: a finished book reports finished instead of inventing text.
            request = self._turn(
                db,
                {"id": "poke-4", "kind": "incoming", "at": (start + timedelta(minutes=20)).isoformat(),
                 "text": "Still reading?"},
                {"action": "Closes the finished book."},
                start + timedelta(minutes=20))
            self.assertEqual(request["reading"], {"book": "tokens", "title": "Book of Tokens",
                                                  "finished": True, "chunks_total": 3,
                                                  "words_total": 250})

    def test_no_passage_without_a_reading_activity(self):
        with TemporaryDirectory() as directory:
            db, start = self._profile(directory)
            request = self._turn(
                db,
                {"id": "chat", "kind": "incoming", "at": start.isoformat(), "text": "Hello."},
                {"action": "Chats.", "reply": "Hello."},
                start)
            self.assertIn("reading_shelf", request)
            self.assertNotIn("reading", request)
            with golem_loop.transaction(db) as connection:
                self.assertEqual(_runtime_config(connection)["reading"]["progress"], {})

    def test_title_match_without_explicit_book_id(self):
        book = book_for = reading.book_for_activity(
            {"reading": {"books": {"tokens": {"id": "tokens", "title": "Book of Tokens",
                                              "path": "/nonexistent", "chunk_words": 100}}}},
            {"kind": "reading", "data": {"topic": "Book of Tokens"}})
        self.assertEqual(book["id"], "tokens")


if __name__ == "__main__":
    unittest.main()
